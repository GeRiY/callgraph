//! Eszköz-paraméter → `show`-lekérdezés leképezés. A lekérdezést a meglévő `show` parancs futtatja (ugyanaz a
//! motor, ugyanaz a tömör kimenet és kimeneti korlát, mint a CLI-ben) — itt csak az argumentumlista készül. A
//! `locate` eszköz ugyanígy a `locate` parancsot futtatja.

use super::guard::ProjectRoot;
use super::params::{
    FieldParams, FindCallersParams, FrameworkViewParams, ImpactParams, LocateParams,
    MethodBodyParams, NotesParams, OutlineParams, SearchKind, SearchParams, TraceParams,
};

/// Sorsávnak látszik-e egy metódusnév helyére írt érték (`120-140`, `L120-L140`, `120`).
fn looks_like_range(value: &str) -> bool {
    let value = value.trim();
    value
        .trim_start_matches(['L', 'l'])
        .starts_with(|c: char| c.is_ascii_digit())
        && value
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, 'L' | 'l' | '-' | ':' | '.' | ' '))
}

/// A `find_callers` megengedett mélysége.
const MAX_DEPTH: u8 = 5;

/// A futtatott CLI-parancs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Subcommand {
    /// `show` (minden eszköz, a `locate` kivételével).
    Show,
    /// `locate`: a kifejezések a cél helyett.
    Locate,
    /// `trace`: a cél egy route / controller-akció / oldal neve, nem út.
    Trace,
    /// `field`: a cél egy `<Modell>.<mező>` pár, nem út.
    Field,
    /// `impact`: a git diff módosult szimbólumai; nincs cél-út.
    Impact,
    /// `callers --def <fájl>::<metódus>`: definícióhoz horgonyzott hívó-keresés (a `find_callers` `method` módja).
    Callers,
}

/// Egy `show`- (vagy `locate`-) hívás leírása, a gyökér feloldása előtt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShowQuery {
    /// Projekt-alias (`None` = a szerver munkakönyvtára).
    pub project: Option<String>,
    command: Subcommand,
    /// A cél (fájl vagy mappa), a gyökérhez képest.
    path: String,
    /// `::metódus` szelektorok a célhoz (üres = az egész cél).
    methods: Vec<String>,
    /// A `show` kapcsolói (`--format`, `--grep` …).
    flags: Vec<String>,
}

impl ShowQuery {
    fn new(project: Option<String>, path: String, full: bool) -> Self {
        let flags = if full {
            vec!["--full".into()]
        } else {
            Vec::new()
        };
        Self {
            project,
            command: Subcommand::Show,
            path,
            methods: Vec::new(),
            flags,
        }
    }

    fn flag(mut self, name: &str, value: impl Into<String>) -> Self {
        self.flags.push(name.into());
        self.flags.push(value.into());
        self
    }

    /// `--layer <név>`, ha meg van adva (üres = nincs szűrő).
    fn layer(self, layer: Option<String>) -> Self {
        match layer.filter(|l| !l.trim().is_empty()) {
            Some(layer) => self.flag("--layer", layer),
            None => self,
        }
    }

    /// `outline`: `--format <f>` és opcionálisan `<út>::<metódus>`.
    pub(crate) fn outline(p: OutlineParams) -> Result<Self, String> {
        let format = p.format.unwrap_or_default().as_str();
        let mut query = Self::new(p.project, p.path, p.full)
            .flag("--format", format)
            .layer(p.layer);
        if let Some(method) = p.method.filter(|m| !m.is_empty()) {
            query.methods.push(method);
        }
        Ok(query)
    }

    /// `method_body`: `<út>::<m1> <út>::<m2> … --body`.
    pub(crate) fn method_body(p: MethodBodyParams) -> Result<Self, String> {
        let mut lines = p
            .lines
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned);
        let mut methods: Vec<String> = p
            .method
            .into_vec()
            .into_iter()
            .map(|m| m.trim().to_owned())
            .filter(|m| !m.is_empty())
            .collect();
        // `method: "120-140"` (sáv a metódus helyén): a fájl sorai
        if lines.is_none() && methods.len() == 1 && looks_like_range(&methods[0]) {
            lines = methods.pop();
        }
        // `__top__` / `__module__` + sáv: a kért fájl-sorok (nem a top-level kód sávja; a Vue-nak nincs is ilyenje)
        if lines.is_some()
            && methods
                .iter()
                .all(|m| crate::query::format::top_level::is_pseudo_name(m))
        {
            methods.clear();
        }
        // metódus nélkül a sáv a fájlé: `--lines a-b` (a CLI értelmezi: `a`, `a-b`, `a-`, `L120-L140`)
        if let Some(lines) = lines.as_deref().filter(|_| methods.is_empty()) {
            return Ok(Self::new(p.project, p.path, p.full).flag("--lines", lines));
        }
        if methods.is_empty() {
            return Err(crate::t!(
                "method_body needs 'method' (a name or an array) or 'lines' (\"120-140\" = those file lines).",
                "A method_body 'method'-ot (név vagy tömb) vagy 'lines'-t vár (\"120-140\" = a fájl e sorai)."
            )
            .into());
        }
        let mut query = Self::new(p.project, p.path, p.full);
        query.flags.push("--body".into());
        if p.raw {
            query.flags.push("--raw".into());
        } else if p.doc {
            query.flags.push("--doc".into());
        }
        // metódussal a sáv a metódus(ok) törzsét szűkíti (fájl-sorszám szerint)
        if let Some(lines) = lines {
            query.flags.push("--lines".into());
            query.flags.push(lines);
        }
        query.methods = methods;
        Ok(query)
    }

    /// `find_callers`: `--grep <minta> --depth <n> [--guess]` a hatókörön.
    pub(crate) fn find_callers(p: FindCallersParams) -> Result<Self, String> {
        let depth = p.depth.unwrap_or(1);
        if !(1..=MAX_DEPTH).contains(&depth) {
            return Err(crate::tf!(
                "'depth' must be between 1 and {MAX_DEPTH} (got: {depth}).",
                "A 'depth' 1 és {MAX_DEPTH} között lehet (kaptam: {depth})."
            ));
        }
        // `path` + `method`: a definícióhoz horgonyzott keresés (`callers --def --depth <n> <út>::<metódus>`)
        if let Some(method) = p
            .method
            .map(|m| m.trim().to_owned())
            .filter(|m| !m.is_empty())
        {
            let Some(path) = p.path.filter(|path| !path.trim().is_empty()) else {
                return Err(crate::t!(
                    "'method' needs 'path': the file that defines the method.",
                    "A 'method' mellé 'path' kell: a metódust definiáló fájl."
                )
                .into());
            };
            // a `Self::new` a `full`-ból `--full` kapcsolót ad: a `callers` is érti (a kimeneti korlát nélkül)
            let mut query = Self::new(p.project, path, p.full);
            query.command = Subcommand::Callers;
            query.flags.push("--def".into());
            let mut query = query.flag("--depth", depth.to_string());
            query.methods.push(method);
            return Ok(query);
        }
        let path = p.path.unwrap_or_default();
        let mut query = Self::new(p.project, path, p.full)
            .flag("--grep", non_empty(p.pattern)?)
            .flag("--depth", depth.to_string());
        if p.guess {
            query.flags.push("--guess".into());
        }
        if p.by_layer {
            query.flags.push("--by-layer".into());
        }
        if p.compact {
            query.flags.push("--compact".into());
        }
        Ok(query.layer(p.layer))
    }

    /// `search`: `--strings <minta>` vagy `--const <minta>`.
    pub(crate) fn search(p: SearchParams) -> Result<Self, String> {
        let flag = match p.kind {
            SearchKind::Strings => "--strings",
            SearchKind::Constants => "--const",
            SearchKind::Uses => "--uses",
        };
        let path = p.path.unwrap_or_default();
        Ok(Self::new(p.project, path, p.full)
            .flag(flag, non_empty(p.pattern)?)
            .layer(p.layer))
    }

    /// `framework_view`: `--format <nézet>`.
    pub(crate) fn framework_view(p: FrameworkViewParams) -> Result<Self, String> {
        Ok(Self::new(p.project, p.path, p.full).flag("--format", p.view.as_str()))
    }

    /// `notes` (pilot): `--notes <minta>` (üres minta = minden jegyzet) a hatókörön; csak olvas.
    pub(crate) fn notes(p: NotesParams) -> Result<Self, String> {
        let path = p.path.unwrap_or_default();
        Ok(Self::new(p.project, path, false).flag("--notes", p.pattern.unwrap_or_default()))
    }

    /// `locate`: `--all` és a kifejezések (`--` után, hogy a `-`-sel kezdődő se legyen kapcsoló). A kifejezések
    /// nem utak, nem kell őket a gyökérre ellenőrizni.
    pub(crate) fn locate(p: LocateParams) -> Result<Self, String> {
        let terms: Vec<String> = p
            .terms
            .into_vec()
            .into_iter()
            .filter(|t| !t.trim().is_empty())
            .collect();
        if terms.is_empty() {
            return Err(crate::t!(
                "'terms' needs at least one name or term from the task.",
                "A 'terms' legalább egy nevet vagy fogalmat vár a feladatból."
            )
            .into());
        }
        let mut query = Self::new(p.project, String::new(), false);
        query.command = Subcommand::Locate;
        if p.all {
            query.flags.push("--all".into());
        }
        query.flags.push("--".into());
        query.flags.extend(terms);
        Ok(query)
    }

    /// `trace`: `<cél>` (route-név, `Ctrl::metódus`, oldal); a cél nem út, nem kell a gyökérre ellenőrizni.
    pub(crate) fn trace(p: TraceParams) -> Result<Self, String> {
        let target = p.target.trim().to_owned();
        if target.is_empty() || target.starts_with('-') {
            return Err(crate::t!(
                "'target' needs a route name, a controller action or a page.",
                "A 'target' egy route-nevet, controller-akciót vagy oldalt vár."
            )
            .into());
        }
        let mut query = Self::new(p.project, String::new(), false);
        query.command = Subcommand::Trace;
        query.flags.push(target);
        let to = p.to.as_deref().map(str::trim).filter(|to| !to.is_empty());
        if let Some(to) = to {
            query.flags.push("--to".into());
            query.flags.push(to.to_owned());
        }
        if p.effects == Some(true) {
            query.flags.push("--effects".into());
            if p.full {
                query.flags.push("--full".into());
            }
        }
        if let Some(budget) = p.budget.filter(|budget| *budget > 0) {
            query.flags.push("--budget".into());
            query.flags.push(budget.to_string());
        }
        if (p.effects == Some(true) || to.is_some())
            && let Some(depth) = p.depth
        {
            query.flags.push("--depth".into());
            query.flags.push(depth.to_string());
        }
        Ok(query)
    }

    /// `field`: `<Modell>.<mező>`; a cél nem út, nem kell a gyökérre ellenőrizni.
    pub(crate) fn field(p: FieldParams) -> Result<Self, String> {
        let target = p.target.trim().to_owned();
        if crate::field::Target::parse(&target).is_none() {
            return Err(crate::t!(
                "'target' needs <Class>.<field>, e.g. Client.phone.",
                "A 'target' <Osztály>.<mező> alakot vár, pl. Client.phone."
            )
            .into());
        }
        let mut query = Self::new(p.project, String::new(), false);
        query.command = Subcommand::Field;
        query.flags.push(target);
        Ok(query)
    }

    /// `impact`: `--staged` or `--diff <range>` (none = the working tree), `--depth <n>`; never reads stdin (`--diff -`
    /// is refused: the server's stdin is the protocol).
    pub(crate) fn impact(p: ImpactParams) -> Result<Self, String> {
        let mut query = Self::new(p.project, String::new(), false);
        query.command = Subcommand::Impact;
        if p.staged {
            query.flags.push("--staged".into());
        } else if let Some(range) = p
            .diff
            .map(|d| d.trim().to_owned())
            .filter(|d| !d.is_empty())
        {
            if range.starts_with('-') {
                return Err(crate::t!(
                    "'diff' needs a revision range such as main...HEAD or HEAD~3.",
                    "A 'diff' revízió-tartományt vár, pl. main...HEAD vagy HEAD~3."
                )
                .into());
            }
            query = query.flag("--diff", range);
        }
        if let Some(depth) = p.depth {
            if !(1..=crate::impact::MAX_DEPTH).contains(&usize::from(depth)) {
                return Err(crate::tf!(
                    "'depth' must be between 1 and {} (got: {depth}).",
                    "A 'depth' 1 és {} között lehet (kaptam: {depth}).",
                    crate::impact::MAX_DEPTH
                ));
            }
            query = query.flag("--depth", depth.to_string());
        }
        Ok(query)
    }

    /// A cél (fájl vagy mappa) a gyökérhez képest, ahogy a kérésben állt (a `locate`-nél üres). Csak a memóriában
    /// élő `locate`-követés használja (`stats::McpStats`), nem tárolódik.
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    /// Egy fájl tartalmát mutató `show` (outline, `method_body`, keresés …): a látott verzió megjegyzéséhez.
    pub(crate) fn shows_a_file(&self) -> bool {
        matches!(self.command, Subcommand::Show)
    }

    /// A hívás változata a helyi statisztikához (`stats::variant`): rögzített nevek (a formátum / nézet, a fő
    /// kapcsolók), a kért szöveg nélkül; csak helyben tárolódik.
    pub(crate) fn stats_variant(&self, tool: crate::stats::CommandKind) -> Option<String> {
        let sub = match self.command {
            Subcommand::Trace => Some("trace"),
            Subcommand::Field => Some("field"),
            Subcommand::Impact => Some("impact"),
            Subcommand::Show | Subcommand::Locate | Subcommand::Callers => None,
        };
        crate::stats::variant(tool, sub, &self.flags)
    }

    /// A kért szimbólum(ok) szövege a helyi használati méréshez (`stats::ToolCall::symbol`, csak a memóriában): a
    /// metódusnevek, a hívó-minta (`--grep`), és a string- / konstans-keresés szövege, ha egyetlen azonosító. A
    /// `locate` kifejezései nem számítanak.
    pub(crate) fn symbol(&self) -> Option<String> {
        if self.command == Subcommand::Locate {
            return None;
        }
        if !self.methods.is_empty() {
            return Some(self.methods.join(" "));
        }
        let value = |flag: &str| {
            self.flags
                .iter()
                .position(|f| f == flag)
                .and_then(|i| self.flags.get(i + 1))
        };
        if let Some(pattern) = value("--grep") {
            return Some(pattern.clone());
        }
        ["--const", "--strings", "--uses"]
            .into_iter()
            .find_map(value)
            .and_then(|text| crate::stats::single_identifier(text.as_str()))
    }

    /// Egy értékes kapcsoló értéke (`--grep <minta>`).
    fn value(&self, flag: &str) -> Option<&String> {
        self.flags
            .iter()
            .position(|f| f == flag)
            .and_then(|i| self.flags.get(i + 1))
    }

    /// A `find_callers` fájlhoz kötött célja: `(fájl, metódus, mélység)` — a minta fájlnak látszó céllal
    /// (`app/X.php::m`, `--grep` mód), vagy a `path` + `method` mód (`callers --def`). A futtató ebből dönti el, hogy
    /// a nem létező fájlra a CLI `callers` őszinte hibáját adja-e (`Not found: … Did you mean …`) a néma „nincs
    /// találat” (ill. a `--def` puszta „nincs ilyen fájl” hibája) helyett.
    pub(crate) fn file_target(&self) -> Option<(&str, &str, &str)> {
        let depth = self.value("--depth").map_or("1", String::as_str);
        match self.command {
            Subcommand::Show => {
                let (file, method) = crate::cli::path_like_target(self.value("--grep")?)?;
                Some((file, method, depth))
            }
            Subcommand::Callers => {
                let method = self.methods.first()?;
                Some((self.path.as_str(), method.as_str(), depth))
            }
            _ => None,
        }
    }

    /// A `find_callers` `Osztály.mező` alakú mintája (`Order.status`, `App\Models\Order.status` — ugyanaz az
    /// alak-vizsgálat, mint a CLI `callers` parancsáé): `(minta, mélység, --full)`. A futtató a CLI mező-módjára
    /// (`callers <Osztály>.<mező>`: a mező írói és azok hívói) irányítja, ha a cél valóban egy PHP-osztály mezője.
    /// Rétegre szűrve / bontva (`layer`, `by_layer`) a minta minta marad (a mező-mód ezeket nem ismeri).
    pub(crate) fn field_target(&self) -> Option<(&str, &str, bool)> {
        if self.command != Subcommand::Show {
            return None;
        }
        let has = |flag: &str| self.flags.iter().any(|f| f == flag);
        if has("--by-layer") || has("--layer") {
            return None;
        }
        let pattern = self.value("--grep")?;
        let depth = self.value("--depth").map_or("1", String::as_str);
        crate::cli::field_target(pattern).then_some((pattern.as_str(), depth, has("--full")))
    }

    /// A parancs eleje: a parancs neve és a feloldott gyökér (a `show`-nál a kimenet címkéje is).
    pub(crate) fn head(&self, root: &ProjectRoot) -> Vec<String> {
        let mut args = vec![
            match self.command {
                Subcommand::Show => "show",
                Subcommand::Locate => "locate",
                Subcommand::Trace => "trace",
                Subcommand::Field => "field",
                Subcommand::Impact => "impact",
                Subcommand::Callers => "callers",
            }
            .to_owned(),
            "--project".to_owned(),
            root.root().display().to_string(),
        ];
        if self.command == Subcommand::Show {
            args.extend(["--label".to_owned(), root.label().to_owned()]);
        }
        args
    }

    /// A `show` argumentumai (`show` és `--project`/`--label` nélkül): kapcsolók, majd a gyökéren belülre
    /// ellenőrzött cél(ok). A `locate`-nél csak a kapcsolók és a kifejezések.
    pub(crate) fn to_args(&self, root: &ProjectRoot) -> Result<Vec<String>, String> {
        if matches!(
            self.command,
            Subcommand::Locate | Subcommand::Trace | Subcommand::Field | Subcommand::Impact
        ) {
            return Ok(self.flags.clone());
        }
        let target = root.resolve(&self.path)?;
        let mut args = self.flags.clone();
        if self.methods.is_empty() {
            args.push(target);
        } else {
            args.extend(self.methods.iter().map(|m| format!("{target}::{m}")));
        }
        Ok(args)
    }
}

fn non_empty(pattern: String) -> Result<String, String> {
    if pattern.is_empty() {
        return Err(crate::t!(
            "'pattern' must not be empty.",
            "A 'pattern' nem lehet üres."
        )
        .into());
    }
    Ok(pattern)
}

#[cfg(test)]
mod tests {
    use super::super::params::{FrameworkView, OneOrMany, OutlineFormat};
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    fn root() -> ProjectRoot {
        ProjectRoot::new(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
            "cg".into(),
        )
        .unwrap()
    }

    #[test]
    fn outline_maps_format_method_and_full() {
        let q = ShowQuery::outline(OutlineParams {
            path: "src/main.rs".into(),
            format: Some(OutlineFormat::Flow),
            method: Some("main".into()),
            full: true,
            ..OutlineParams::default()
        })
        .unwrap();
        let file = std::path::Path::new("src")
            .join("main.rs")
            .display()
            .to_string();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--full", "--format", "flow", &format!("{file}::main")])
        );
        let q = ShowQuery::outline(OutlineParams {
            path: "src".into(),
            ..OutlineParams::default()
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--format", "outline", "src"])
        );
    }

    #[test]
    fn method_body_selects_every_method() {
        let q = ShowQuery::method_body(MethodBodyParams {
            path: "Cargo.toml".into(),
            method: OneOrMany::Many(s(&["a", "", "b"])),
            ..MethodBodyParams::default()
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--body", "Cargo.toml::a", "Cargo.toml::b"])
        );
        assert!(ShowQuery::method_body(MethodBodyParams::default()).is_err());
        let q = ShowQuery::method_body(MethodBodyParams {
            path: "Cargo.toml".into(),
            method: OneOrMany::One("a".into()),
            doc: true,
            ..MethodBodyParams::default()
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--body", "--doc", "Cargo.toml::a"])
        );
        let q = ShowQuery::method_body(MethodBodyParams {
            path: "Cargo.toml".into(),
            method: OneOrMany::One("a".into()),
            raw: true,
            ..MethodBodyParams::default()
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--body", "--raw", "Cargo.toml::a"])
        );
    }

    #[test]
    fn method_body_lines_replace_the_method() {
        let q = ShowQuery::method_body(MethodBodyParams {
            path: "Cargo.toml".into(),
            lines: Some(" 10-20 ".into()),
            ..MethodBodyParams::default()
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--lines", "10-20", "Cargo.toml"])
        );
        // metódussal a sáv a metódus törzsét szűkíti
        let q = ShowQuery::method_body(MethodBodyParams {
            path: "Cargo.toml".into(),
            method: OneOrMany::One("a".into()),
            lines: Some("10-20".into()),
            ..MethodBodyParams::default()
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--body", "--lines", "10-20", "Cargo.toml::a"])
        );
        // üres `lines` + nincs metódus: hiba
        assert!(
            ShowQuery::method_body(MethodBodyParams {
                path: "Cargo.toml".into(),
                lines: Some(String::new()),
                ..MethodBodyParams::default()
            })
            .is_err()
        );
    }

    #[test]
    fn method_body_top_or_a_range_as_method_means_file_lines() {
        // `__top__` + sáv: a kért fájl-sorok (nem a top-level kód)
        for top in ["__top__", "__module__"] {
            let q = ShowQuery::method_body(MethodBodyParams {
                path: "Cargo.toml".into(),
                method: OneOrMany::One(top.into()),
                lines: Some("20-25".into()),
                ..MethodBodyParams::default()
            })
            .unwrap();
            assert_eq!(
                q.to_args(&root()).unwrap(),
                s(&["--lines", "20-25", "Cargo.toml"])
            );
        }
        // a metódus helyére írt sáv: a fájl sorai
        for range in ["120-140", "L120-L140", "7"] {
            let q = ShowQuery::method_body(MethodBodyParams {
                path: "Cargo.toml".into(),
                method: OneOrMany::One(range.into()),
                ..MethodBodyParams::default()
            })
            .unwrap();
            assert_eq!(
                q.to_args(&root()).unwrap(),
                s(&["--lines", range, "Cargo.toml"])
            );
        }
        // valódi metódus + top: a metódus-ág marad
        let q = ShowQuery::method_body(MethodBodyParams {
            path: "Cargo.toml".into(),
            method: OneOrMany::Many(s(&["__top__", "run"])),
            lines: Some("1-5".into()),
            ..MethodBodyParams::default()
        })
        .unwrap();
        assert!(q.to_args(&root()).unwrap().contains(&"--body".to_owned()));
        // semmi: egysoros hiba a helyes hívással
        let error = ShowQuery::method_body(MethodBodyParams {
            path: "Cargo.toml".into(),
            ..MethodBodyParams::default()
        })
        .unwrap_err();
        assert!(error.contains("lines") && !error.contains('\n'), "{error}");
        assert!(!looks_like_range("run2") && !looks_like_range("L") && looks_like_range("l12"));
    }

    #[test]
    fn find_callers_with_path_and_method_is_anchored_on_the_definition() {
        let q = ShowQuery::find_callers(FindCallersParams {
            path: Some("Cargo.toml".into()),
            method: Some("run".into()),
            depth: Some(2),
            ..FindCallersParams::default()
        })
        .unwrap();
        let root = root();
        assert_eq!(q.head(&root)[0], "callers");
        assert_eq!(q.head(&root).len(), 3);
        assert_eq!(
            q.to_args(&root).unwrap(),
            s(&["--def", "--depth", "2", "Cargo.toml::run"])
        );
        assert_eq!(q.symbol().as_deref(), Some("run"));
        // a teljes argumentumlista a CLI-n definíció-keresésként értelmeződik (a fájl a gyökérhez képest létezik)
        let mut args = q.head(&root);
        args.extend(q.to_args(&root).unwrap());
        assert!(matches!(
            crate::cli::CliArgs::parse(args).unwrap(),
            crate::cli::CliArgs::CallersOf { depth: 2, .. }
        ));
        // `full`: a `--full` kapcsoló; a névteres konténer (`Ns\Típus::metódus`) egyben marad a szelektorban
        let full = ShowQuery::find_callers(FindCallersParams {
            path: Some("Cargo.toml".into()),
            method: Some("App\\Services\\Mailer::send".into()),
            full: true,
            ..FindCallersParams::default()
        })
        .unwrap();
        assert_eq!(
            full.to_args(&root).unwrap(),
            s(&[
                "--full",
                "--def",
                "--depth",
                "1",
                "Cargo.toml::App\\Services\\Mailer::send"
            ])
        );
        let mut args = full.head(&root);
        args.extend(full.to_args(&root).unwrap());
        match crate::cli::CliArgs::parse(args).unwrap() {
            crate::cli::CliArgs::CallersOf { method, full, .. } => {
                assert_eq!(method, "App\\Services\\Mailer::send");
                assert!(full);
            }
            other => panic!("{other:?}"),
        }
        // `method` fájl nélkül: hiba; üres `method`: a minta kell
        let no_path = FindCallersParams {
            method: Some("run".into()),
            ..FindCallersParams::default()
        };
        assert!(ShowQuery::find_callers(no_path).is_err());
        let blank = FindCallersParams {
            method: Some(" ".into()),
            ..FindCallersParams::default()
        };
        assert!(ShowQuery::find_callers(blank).is_err());
    }

    #[test]
    fn find_callers_with_a_path_like_pattern_exposes_the_file_target() {
        let q = ShowQuery::find_callers(FindCallersParams {
            pattern: "app/Servces/Gateway.php::charge".into(),
            depth: Some(2),
            ..FindCallersParams::default()
        })
        .unwrap();
        assert_eq!(
            q.file_target(),
            Some(("app/Servces/Gateway.php", "charge", "2"))
        );
        // a névteres típus és a reguláris kifejezés minta marad; a `path` + `method` mód nem minta-mód
        for pattern in ["App\\Services\\Gateway::charge", "(^|::)charge$", "charge"] {
            let q = ShowQuery::find_callers(FindCallersParams {
                pattern: pattern.into(),
                ..FindCallersParams::default()
            })
            .unwrap();
            assert_eq!(q.file_target(), None, "{pattern}");
        }
        let anchored = ShowQuery::find_callers(FindCallersParams {
            path: Some("Cargo.toml".into()),
            method: Some("run".into()),
            ..FindCallersParams::default()
        })
        .unwrap();
        // a `path` + `method` mód fájlja is cél: a hiányzó fájl ugyanazt a hibát kapja, mint a minta-módban
        assert_eq!(anchored.file_target(), Some(("Cargo.toml", "run", "1")));
    }

    #[test]
    fn find_callers_with_a_class_field_pattern_exposes_the_field_target() {
        let q = ShowQuery::find_callers(FindCallersParams {
            pattern: "Order.status".into(),
            depth: Some(2),
            full: true,
            ..FindCallersParams::default()
        })
        .unwrap();
        assert_eq!(q.field_target(), Some(("Order.status", "2", true)));
        let namespaced = ShowQuery::find_callers(FindCallersParams {
            pattern: "App\\Models\\Order.status".into(),
            ..FindCallersParams::default()
        })
        .unwrap();
        assert_eq!(
            namespaced.field_target(),
            Some(("App\\Models\\Order.status", "1", false))
        );
        // metódus, reguláris kifejezés, JS-kulcs, kisbetűs fogadó: minta marad
        for pattern in [
            "Order::status",
            "(^|::|\\.|->)status$",
            "useForm.js::submit",
            "order.status",
            "status",
        ] {
            let q = ShowQuery::find_callers(FindCallersParams {
                pattern: pattern.into(),
                ..FindCallersParams::default()
            })
            .unwrap();
            assert_eq!(q.field_target(), None, "{pattern}");
        }
        // rétegre bontva / szűrve a mező-mód nem él
        let by_layer = ShowQuery::find_callers(FindCallersParams {
            pattern: "Order.status".into(),
            by_layer: true,
            ..FindCallersParams::default()
        })
        .unwrap();
        assert_eq!(by_layer.field_target(), None);
        let anchored = ShowQuery::find_callers(FindCallersParams {
            path: Some("app/Order.php".into()),
            method: Some("status".into()),
            ..FindCallersParams::default()
        })
        .unwrap();
        assert_eq!(anchored.field_target(), None);
    }

    #[test]
    fn find_callers_compact_becomes_the_compact_flag() {
        let q = ShowQuery::find_callers(FindCallersParams {
            pattern: "execute".into(),
            depth: Some(2),
            compact: true,
            ..FindCallersParams::default()
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--grep", "execute", "--depth", "2", "--compact", "."])
        );
    }

    #[test]
    fn find_callers_validates_depth_and_defaults_to_root() {
        let q = ShowQuery::find_callers(FindCallersParams {
            pattern: "Repo::find".into(),
            depth: Some(3),
            guess: true,
            ..FindCallersParams::default()
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--grep", "Repo::find", "--depth", "3", "--guess", "."])
        );
        for depth in [0, 6] {
            let p = FindCallersParams {
                pattern: "x".into(),
                depth: Some(depth),
                ..FindCallersParams::default()
            };
            assert!(ShowQuery::find_callers(p).is_err());
        }
        assert!(ShowQuery::find_callers(FindCallersParams::default()).is_err());
    }

    #[test]
    fn search_and_framework_views_map_to_flags() {
        let q = ShowQuery::search(SearchParams {
            kind: SearchKind::Constants,
            pattern: "STATUS".into(),
            path: Some("src".into()),
            project: Some("alias".into()),
            layer: None,
            full: false,
        })
        .unwrap();
        assert_eq!(q.project.as_deref(), Some("alias"));
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--const", "STATUS", "src"])
        );
        let q = ShowQuery::framework_view(FrameworkViewParams {
            view: FrameworkView::Routes,
            path: "src".into(),
            project: None,
            full: false,
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--format", "routes", "src"])
        );
    }

    #[test]
    fn layer_params_map_to_the_layer_flags() {
        let q = ShowQuery::outline(OutlineParams {
            path: "src".into(),
            layer: Some("service".into()),
            ..OutlineParams::default()
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--format", "outline", "--layer", "service", "src"])
        );
        let q = ShowQuery::find_callers(FindCallersParams {
            pattern: "Repo::find".into(),
            depth: Some(2),
            layer: Some("controller".into()),
            by_layer: true,
            ..FindCallersParams::default()
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&[
                "--grep",
                "Repo::find",
                "--depth",
                "2",
                "--by-layer",
                "--layer",
                "controller",
                "."
            ])
        );
        let q = ShowQuery::search(SearchParams {
            kind: SearchKind::Strings,
            pattern: "x".into(),
            path: None,
            project: None,
            layer: Some(" ".into()),
            full: false,
        })
        .unwrap();
        assert_eq!(q.to_args(&root()).unwrap(), s(&["--strings", "x", "."]));
    }

    #[test]
    fn search_uses_maps_to_the_uses_flag() {
        let q = ShowQuery::search(SearchParams {
            kind: SearchKind::Uses,
            pattern: "Order.status".into(),
            path: None,
            project: None,
            layer: None,
            full: true,
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--full", "--uses", "Order.status", "."])
        );
    }

    #[test]
    fn notes_maps_to_the_notes_flag() {
        let q = ShowQuery::notes(NotesParams {
            pattern: Some("cache".into()),
            path: Some("src".into()),
            project: None,
        })
        .unwrap();
        assert_eq!(q.to_args(&root()).unwrap(), s(&["--notes", "cache", "src"]));
        let q = ShowQuery::notes(NotesParams::default()).unwrap();
        assert_eq!(q.to_args(&root()).unwrap(), s(&["--notes", "", "."]));
    }

    #[test]
    fn locate_maps_terms_after_a_separator() {
        let q = ShowQuery::locate(LocateParams {
            terms: OneOrMany::Many(s(&["RefundController", " ", "-odd"])),
            project: Some("alias".into()),
            all: true,
        })
        .unwrap();
        assert_eq!(q.project.as_deref(), Some("alias"));
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--all", "--", "RefundController", "-odd"])
        );
        let head = q.head(&root());
        assert_eq!(head[0], "locate");
        assert!(!head.contains(&"--label".to_owned()), "{head:?}");
        let show = ShowQuery::notes(NotesParams::default()).unwrap();
        assert_eq!(show.head(&root())[0], "show");
        assert!(show.head(&root()).contains(&"--label".to_owned()));
        assert!(ShowQuery::locate(LocateParams::default()).is_err());
    }

    /// A használati mérés szimbóluma: metódusnevek, hívó-minta, egyetlen azonosítós keresés; a `locate`, a
    /// szabad szöveges keresés és a jegyzet-minta nem.
    #[test]
    fn the_symbol_names_methods_patterns_and_single_identifiers() {
        let body = ShowQuery::method_body(MethodBodyParams {
            path: "app/Order.php".into(),
            method: OneOrMany::Many(s(&["cancel", "refund"])),
            ..MethodBodyParams::default()
        })
        .unwrap();
        assert_eq!(body.symbol().as_deref(), Some("cancel refund"));
        let callers = ShowQuery::find_callers(FindCallersParams {
            pattern: "Order::cancel".into(),
            ..FindCallersParams::default()
        })
        .unwrap();
        assert_eq!(callers.symbol().as_deref(), Some("Order::cancel"));
        let search = |kind, pattern: &str| {
            ShowQuery::search(SearchParams {
                kind,
                pattern: pattern.into(),
                path: None,
                project: None,
                layer: None,
                full: false,
            })
            .unwrap()
            .symbol()
        };
        assert_eq!(
            search(SearchKind::Constants, "STATUS_ACTIVE").as_deref(),
            Some("STATUS_ACTIVE")
        );
        assert_eq!(search(SearchKind::Strings, "Order not found"), None);
        let outline = ShowQuery::outline(OutlineParams {
            path: "app".into(),
            ..OutlineParams::default()
        })
        .unwrap();
        assert_eq!(outline.symbol(), None);
        let notes = ShowQuery::notes(NotesParams {
            pattern: Some("refund".into()),
            ..NotesParams::default()
        })
        .unwrap();
        assert_eq!(notes.symbol(), None);
        let locate = ShowQuery::locate(LocateParams {
            terms: OneOrMany::One("--grep".into()),
            ..LocateParams::default()
        })
        .unwrap();
        assert_eq!(locate.symbol(), None);
    }

    #[test]
    fn field_maps_the_target_and_rejects_other_shapes() {
        let query = ShowQuery::field(FieldParams {
            target: " Client.phone ".into(),
            project: Some("shop".into()),
        })
        .unwrap();
        assert_eq!(query.head(&root())[0], "field");
        assert!(!query.head(&root()).contains(&"--label".to_owned()));
        assert_eq!(query.to_args(&root()).unwrap(), s(&["Client.phone"]));
        assert_eq!(query.project.as_deref(), Some("shop"));
        assert_eq!(query.symbol(), None);
        for bad in ["", "Client", "--project", "Client.pho ne"] {
            let q = ShowQuery::field(FieldParams {
                target: bad.into(),
                project: None,
            });
            assert!(q.is_err(), "{bad}");
        }
    }

    #[test]
    fn impact_maps_the_range_staged_and_depth() {
        let head = ShowQuery::impact(ImpactParams::default()).unwrap();
        assert_eq!(head.head(&root())[0], "impact");
        assert!(!head.head(&root()).contains(&"--label".to_owned()));
        assert_eq!(head.to_args(&root()).unwrap(), Vec::<String>::new());
        let range = ShowQuery::impact(ImpactParams {
            diff: Some(" main...HEAD ".into()),
            depth: Some(2),
            ..ImpactParams::default()
        })
        .unwrap();
        assert_eq!(
            range.to_args(&root()).unwrap(),
            s(&["--diff", "main...HEAD", "--depth", "2"])
        );
        let staged = ShowQuery::impact(ImpactParams {
            diff: Some("main".into()),
            staged: true,
            ..ImpactParams::default()
        })
        .unwrap();
        assert_eq!(staged.to_args(&root()).unwrap(), s(&["--staged"]));
        for bad in ["-", "--output=x"] {
            let q = ShowQuery::impact(ImpactParams {
                diff: Some(bad.into()),
                ..ImpactParams::default()
            });
            assert!(q.is_err(), "{bad}");
        }
        for depth in [0, 4] {
            let q = ShowQuery::impact(ImpactParams {
                depth: Some(depth),
                ..ImpactParams::default()
            });
            assert!(q.is_err(), "{depth}");
        }
        assert_eq!(head.symbol(), None);
    }

    #[test]
    fn escaping_targets_are_rejected() {
        let q = ShowQuery::outline(OutlineParams {
            path: "../etc".into(),
            ..OutlineParams::default()
        })
        .unwrap();
        assert!(q.to_args(&root()).is_err());
    }
}
