//! Eszköz-paraméter → `show`-lekérdezés leképezés. A lekérdezést a meglévő `show` parancs futtatja (ugyanaz a
//! motor, ugyanaz a tömör kimenet és kimeneti korlát, mint a CLI-ben) — itt csak az argumentumlista készül. A
//! `locate` eszköz ugyanígy a `locate` parancsot futtatja.

use super::guard::ProjectRoot;
use super::params::{
    FieldParams, FindCallersParams, FrameworkViewParams, ImpactParams, LocateParams,
    MethodBodyParams, NotesParams, OneOrMany, OutlineParams, SearchKind, SearchParams, TraceParams,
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
        if p.path.contains(['*', '?']) {
            return Err(crate::tf!(
                "outline 'path' is a file or directory, not a glob ({}); to find files by pattern use locate '{}'.",
                "Az outline 'path'-ja fájl vagy mappa, nem glob ({}); fájlok minta szerinti kereséséhez: locate '{}'.",
                p.path,
                p.path
            ));
        }
        let format = p.format.unwrap_or_default().as_str();
        let mut query = Self::new(p.project, p.path, p.full)
            .flag("--format", format)
            .layer(p.layer);
        if let Some(depth) = p.depth.filter(|_| format == "layout") {
            query = query.flag("--depth", depth.to_string());
        }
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
                // `modul::függvény` / `Típus::metódus` fájl nélkül: a CLI `callers <cél>` alakja (a modul a fájl neve)
                if method.contains("::") {
                    let mut query = Self::new(p.project, String::new(), p.full);
                    query.command = Subcommand::Callers;
                    query
                        .flags
                        .extend(["--depth".into(), depth.to_string(), method]);
                    return Ok(query);
                }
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
        // csak egy fájl `path`-ja (se minta, se metódus): ki importálja / regisztrálja / rendereli (`uses <fájl>`)
        if p.pattern.trim().is_empty() && std::path::Path::new(path.trim()).extension().is_some() {
            let query = Self::new(p.project, String::new(), p.full).flag("--uses", path.trim());
            return Ok(query.layer(p.layer));
        }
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
        let pattern = non_empty(p.pattern)?;
        // a `-`-lel kezdődő minta (`--z-modal`) `=` alakban megy: külön argumentumként kapcsolónak olvasnák
        let mut query = Self::new(p.project, path, p.full);
        if pattern.starts_with('-') {
            query.flags.push(format!("{flag}={pattern}"));
        } else {
            query = query.flag(flag, pattern);
        }
        if let Some(limit) = p.limit.filter(|_| !p.full) {
            query = query.flag("--limit", limit.to_string());
        }
        Ok(query.layer(p.layer))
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
        let to: Vec<String> =
            p.to.map(OneOrMany::into_vec)
                .unwrap_or_default()
                .into_iter()
                .map(|to| to.trim().to_owned())
                .filter(|to| !to.is_empty())
                .collect();
        for to in &to {
            query.flags.push("--to".into());
            query.flags.push(to.clone());
        }
        // több cél: az összekötő fa, a `--full` itt is érvényes
        if to.len() > 1 && p.full {
            query.flags.push("--full".into());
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
        if (p.effects == Some(true) || !to.is_empty())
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

    /// A megadott paraméterek nevei a statisztikához (`stats::options`: csak a rögzített listából, érték soha).
    pub(crate) fn option_names(&self) -> Vec<&'static str> {
        let mut names = crate::stats::options::names(&self.flags);
        if !self.methods.is_empty() {
            crate::stats::options::add(&mut names, "method");
        }
        if self.project.is_some() {
            crate::stats::options::add(&mut names, "project");
        }
        names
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
            for flag in ["--const=", "--strings=", "--uses="] {
                if let Some(text) = self.flags.iter().find_map(|f| f.strip_prefix(flag)) {
                    return crate::stats::single_identifier(text);
                }
            }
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
        // `callers <modul::függvény>` (nincs `--def`, nincs fájl): a kapcsolók és a cél már a listában van
        let bare_callers =
            self.command == Subcommand::Callers && !self.flags.iter().any(|f| f == "--def");
        if bare_callers
            || matches!(
                self.command,
                Subcommand::Locate | Subcommand::Trace | Subcommand::Field | Subcommand::Impact
            )
        {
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
mod tests;
