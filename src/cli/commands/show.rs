//! A gráf-lekérdezés CLI-parancsa.

use crate::cli::Command;
use crate::error::Result;
use crate::query::format::{BodyMode, FormatterRegistry};
use crate::query::{OutputLimit, QueryEngine, SelectorSet};
use std::io::Write;
use std::path::PathBuf;
#[derive(Clone)]
pub struct ShowCommand {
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
    body_mode: BodyMode,
    grep: Option<String>,
    category: Option<Vec<String>>,
    depth: usize,
    guess: bool,
    /// `--notes <minta>` (PILOT): a jegyzetek keresése a célok alatt, elemzés helyett.
    notes: Option<String>,
    /// A réteg-kapcsolók (`--layer`, `--layers`, `--by-layer`; `crate::profile`); alapból mind ki.
    layers: crate::cli::LayerArgs,
    /// `--compact`: the `--grep --depth N` output without call-site code, grouped by file.
    compact: bool,
    /// `--tests`: a `--strings` a tesztfájlok találatait is kiírja (alapból számláló sorra rövidülnek).
    tests: bool,
    /// `--budget [N]`: a `--format layout` bájt-keretes mappa-indexe.
    budget: Option<usize>,
}
impl ShowCommand {
    /// The `--compact` switch (default off: the output is unchanged).
    pub fn compact(mut self, on: bool) -> Self {
        self.compact = on;
        self
    }
    /// A `--budget [N]` kapcsoló (alapból nincs).
    pub fn budget(mut self, bytes: Option<usize>) -> Self {
        self.budget = bytes;
        self
    }
    /// Projekt-szintű nézetnél `--project` nélkül egy, a munkamappán kívüli abszolút mappa a saját projektje (a
    /// jelölő-fájlos gyökér) — ugyanaz az eredmény, mint `--project`-tel.
    fn outside_root(&self) -> Option<PathBuf> {
        if self.project.is_some()
            || !matches!(
                self.format.as_str(),
                "arch" | "unused" | "clusters" | "risks" | "hotspots"
            )
        {
            return None;
        }
        let [one] = self.paths.as_slice() else {
            return None;
        };
        if !one.is_absolute() || !one.is_dir() {
            return None;
        }
        let path = one.canonicalize().ok()?;
        let cwd = std::env::current_dir().ok()?.canonicalize().ok()?;
        if path.starts_with(&cwd) {
            return None;
        }
        Some(
            crate::project::ProjectLocator::default()
                .locate(&path)
                .root()
                .to_path_buf(),
        )
    }
    /// A `--budget` mappa-index (csak fájlbejárás, nincs elemzés); `None`, ha valamelyik cél nem mappa.
    fn budget_view(&self, selectors: &SelectorSet, budget: usize) -> Option<String> {
        let engine = QueryEngine::new(self.project.as_deref(), None);
        let dirs: Vec<(PathBuf, &PathBuf)> = selectors
            .items
            .iter()
            .filter(|s| s.method.is_none())
            .map(|s| (engine.root().join(&s.file), &s.file))
            .filter(|(dir, _)| dir.is_dir())
            .collect();
        if dirs.len() != selectors.items.len() {
            return None;
        }
        let each = budget / dirs.len().max(1);
        Some(
            dirs.iter()
                .map(|(dir, name)| {
                    crate::query::format::budget_layout::budget_layout(
                        dir,
                        name,
                        each,
                        crate::i18n::lang(),
                    )
                })
                .collect(),
        )
    }
    /// A `--tests` kapcsoló (alapból ki: a tesztfájlok `--strings` találatai kimaradnak).
    pub fn tests(mut self, on: bool) -> Self {
        self.tests = on;
        self
    }
    #[allow(clippy::too_many_arguments)]
    pub fn new(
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
        body_mode: BodyMode,
        grep: Option<String>,
        category: Option<Vec<String>>,
        depth: usize,
        guess: bool,
        notes: Option<String>,
        layers: crate::cli::LayerArgs,
    ) -> Self {
        Self {
            paths,
            project,
            label,
            format,
            full,
            limit,
            lines,
            strings,
            const_filter,
            body,
            body_mode,
            grep,
            category,
            depth,
            guess,
            notes,
            layers,
            compact: false,
            tests: false,
            budget: None,
        }
    }
}
impl Command for ShowCommand {
    fn run(&self, out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32> {
        if let Some(pattern) = self.notes.as_deref() {
            return self.search_notes(pattern, out, _err);
        }
        // `<fájl>::__top__ --lines a-b` (`--body`-val is): a kért fájl-sorok, nem a top-level kód sávja
        if let Some(paths) = self.top_with_lines() {
            let mut plain = self.clone();
            plain.paths = paths;
            plain.body = false;
            return plain.run(out, _err);
        }
        if let Some(root) = self.outside_root() {
            let mut rooted = self.clone();
            rooted.project = Some(root);
            return rooted.run(out, _err);
        }
        // regisztrált nyelv nélküli szövegfájl (TOML, YAML, .env, Dockerfile, …): `--lines`, `--strings` / `--grep`, fejléc
        if let Some(code) = self.plain_text(out, _err)? {
            return Ok(code);
        }
        let selectors = match SelectorSet::parse(&self.paths) {
            Ok(value) => value,
            Err(error) => return Self::report(_err, error),
        };
        // ismeretlen `--category`: hiba az ismert nevekkel (nem csendes üres kimenet)
        if let Some(error) = self.unknown_category() {
            return Self::report(_err, error);
        }
        if self.format == "layout"
            && let Some(budget) = self.budget
            && let Some(text) = self.budget_view(&selectors, budget)
        {
            write!(out, "{text}")?;
            return Ok(0);
        }
        // a projekt-szintű gráf-nézetek nem a sorokból készülnek: a hatókör csak ellenőrzött, nem másolt
        if let Some(code) = self.plain_graph_view(&selectors, out, _err)? {
            return Ok(code);
        }
        // minden lekérdezés a perzisztens projekt-gráfból olvas (crate::graph: a pack a fájlonkénti cache is)
        let engine = QueryEngine::new(self.project.as_deref(), self.label.clone())
            .use_project_graph(true)
            .use_slim_rows(self.slim_rows())
            .with_compact(self.compact)
            .with_std_calls(self.full);
        // réteg-kapcsolók nélkül nincs osztályozó: a kimenet bájtra azonos
        let engine = if self.layers.any() {
            match engine.with_layers(self.layers.layer.as_deref(), self.layers.by_layer) {
                Ok(value) => value,
                Err(error) => return Self::report(_err, error),
            }
        } else {
            engine
        };
        // a `--strings` kiegészítők hatóköre: egyetlen szelektor útja, különben a gyökér
        let scope = match selectors.items.as_slice() {
            [one] if one.file.is_absolute() => one.file.clone(),
            [one] => engine.root().join(&one.file),
            _ => engine.root().to_path_buf(),
        };
        // `--strings --x`: CSS egyedi tulajdonság (nem string-literál)
        if let Some(pattern) = self.strings.as_deref().filter(|p| p.starts_with("--")) {
            let text =
                crate::uses::cssvars::search(engine.root(), &scope, pattern, self.limit, self.full);
            write!(out, "{text}")?;
            return Ok(0);
        }
        let mut rows =
            match engine.query_filtered(&selectors, self.grep.as_deref(), self.category.as_deref())
            {
                Ok(value) => value,
                Err(error) => return Self::report(_err, error),
            };
        if self.depth > 1 && self.grep.is_none() && self.format != "layout" {
            return Self::report(
                _err,
                crate::error::CallgraphError::Usage(
                    crate::t!(
                        "--depth is only meaningful together with --grep.",
                        "A --depth csak --grep-pel együtt értelmezett.",
                    )
                    .into(),
                ),
            );
        }
        // `--grep … --body`: a talált hívó metódusok forrása (a szűrt sorok a hívókat tartják meg);
        // találat nélkül a `--grep` szokásos „nincs találat” kimenete marad
        if self.grep.is_some() && self.body && self.depth <= 1 && !rows.is_empty() {
            let mut text = OutputLimit::from_env(self.full)
                .with_value(self.limit)
                .body(FormatterRegistry::format_body(&rows, self.body_mode, None));
            let trailer = parse_trailer(&engine, &rows, &text, true);
            text.push_str(&trailer);
            write!(out, "{}", engine.relativize(&text))?;
            return Ok(strict_code(&engine));
        }
        if self.layers.by_layer {
            engine.sort_by_layer(&mut rows);
        }
        if let Some(pattern) = self.grep.as_deref() {
            let scope = engine.depth_scope();
            // a lekérdezett fájlok / mappák: az index által kötött 1. szintű hívók is csak ezekből
            let queried: Vec<PathBuf> = selectors
                .items
                .iter()
                .map(|selector| selector.file.clone())
                .collect();
            let mut text = match engine.grep_text_within(
                &rows, &scope, &queried, pattern, self.depth, self.guess, self.full, self.limit,
            ) {
                Ok(value) => value,
                Err(error) => return Self::report(_err, error),
            };
            // a beolvasott (nem csak a talált) fájlok hibái: a „nincs találat” se tűnjön biztosnak
            let trailer = parse_trailer(&engine, &rows, &text, true);
            text.push_str(&trailer);
            write!(out, "{}", engine.relativize(&text))?;
            return Ok(strict_code(&engine));
        }
        if self.body
            || (matches!(self.format.as_str(), "outline" | "api")
                && self.lines.is_none()
                && self.strings.is_none()
                && self.const_filter.is_none())
        {
            // jegyzetek (PILOT): az outline-ba és a --body-ba a sorok, az api-ba `  📝 N` jelölő; jegyzet nélkül
            // a kimenet változatlan
            crate::notes::annotate(&mut rows, engine.root());
        }
        if !self.body
            && matches!(self.format.as_str(), "outline" | "json" | "jsonl")
            && self.lines.is_none()
            && self.strings.is_none()
            && self.const_filter.is_none()
        {
            // csomagok: az outline külső hívásai a csomag rövid címkéjével, a json `package` mezővel; manifest
            // nélkül a kimenet változatlan (a csomagtérkép a `.callgraph/packages.bin`-ből, bélyeg szerint)
            crate::packages::annotate(&mut rows, engine.root());
        }
        if !self.body
            && matches!(
                self.format.as_str(),
                "outline"
                    | "json"
                    | "jsonl"
                    | "inertia"
                    | "ziggy"
                    | "routes"
                    | "middleware"
                    | "forms"
                    | "models"
                    | "i18n"
                    | "classes"
                    | "props"
                    | "livewire"
                    | "filament"
            )
            && self.lines.is_none()
            && self.strings.is_none()
            && self.const_filter.is_none()
        {
            // framework-kötések (Inertia, Laravel): a render-hívás page-fájlja, a page-fájl `rendered by:` sora, a
            // `inertia` nézet, a JS `route('név')` link, a controller `route:` sora és a `ziggy` nézet; framework
            // nélkül a kimenet változatlan
            crate::packages::annotate_frameworks(&mut rows, engine.root(), &self.format);
        }
        let rendered = match self.graph_view(engine.root(), &selectors) {
            Some(result) => result,
            // `coverage`: a gráf-szakasz a motor gyökerével (nem a sorok útjából találgatva)
            None if self.format == "coverage"
                && !self.body
                && self.lines.is_none()
                && self.strings.is_none()
                && self.const_filter.is_none() =>
            {
                Ok(FormatterRegistry::format_coverage_at(&rows, engine.root()))
            }
            None => self.render(&rows),
        };
        let text = match rendered {
            Ok(value) => value,
            Err(error) => return Self::report(_err, error),
        };
        // találat nélküli strings-keresés: ha a név kulcsként / azonosítóként megvan, egy sor a `uses`-ra mutat
        let text = match self.strings.as_deref() {
            Some(pattern) if !pattern.is_empty() => {
                // import-út (`import`) és CSS-szelektor (`css`) sorok: nem string-literálok az indexben
                let extra = crate::uses::styles::strings_extra(
                    engine.root(),
                    &scope,
                    pattern,
                    self.limit,
                    self.full,
                );
                let none = text.starts_with("(no matches)") || text.starts_with("(nincs találat)");
                match (none, extra.is_empty()) {
                    (true, true) => {
                        let hint = crate::uses::cssvars::key_hint(engine.root(), &scope, pattern);
                        text + &hint
                    }
                    (true, false) => extra,
                    (false, _) => text + &extra,
                }
            }
            _ => text,
        };
        // `--layers`: a summary rétegenként, az outline `FILE` soraiban a szerep
        let text = match engine.layer_scope().filter(|_| self.layers.layers) {
            Some(scope) if self.format == "summary" => {
                crate::profile::layered_summary(&rows, scope, crate::i18n::lang())?
            }
            Some(scope) if self.format == "outline" => crate::profile::tag_file_lines(&text, scope),
            _ => text,
        };
        let index = FormatterRegistry::format("method-index", &rows)?;
        let limiter = OutputLimit::from_env(self.full).with_value(self.limit);
        // A callgraph kimenet-korlátja ezekre a formátumokra él: mappán summary, egy fájlon metódus-index.
        let limited = matches!(
            self.format.as_str(),
            "outline" | "flow" | "api" | "mermaid" | "dot"
        ) && !self.body
            && self.lines.is_none()
            && self.strings.is_none()
            && self.const_filter.is_none();
        let text = if !limited {
            text
        } else if rows.len() > 1 {
            let summary = match engine.layer_scope().filter(|_| self.layers.layers) {
                Some(scope) => crate::profile::layered_summary(&rows, scope, crate::i18n::lang())?,
                None => FormatterRegistry::format("summary", &rows)?,
            };
            limiter.directory_summary(text, summary, &self.format, rows.len())
        } else if self.format == "outline" && !self.layers.layers {
            // a metódus-index előtt a kompakt outline (megjegyzések nélkül, tördelt listák, minden tag megvan)
            limiter.compact_or_index(
                &self.format,
                text,
                || crate::query::format::compact_outline(&rows, crate::i18n::lang()),
                index,
            )
        } else {
            limiter.method_index_for(&self.format, text, index)
        };
        // a mappa-summary korlátja: fölötte mappánkénti összesítés
        let text = if self.format == "summary"
            && !self.body
            && self.lines.is_none()
            && self.strings.is_none()
            && self.const_filter.is_none()
            && !self.layers.layers
            && rows.len() > 1
        {
            let max = limiter.limit;
            limiter.summary_or_folders(
                text,
                || crate::query::format::folder_summary(&rows, crate::i18n::lang(), max),
                rows.len(),
            )
        } else {
            text
        };
        // A gépi formátumok (json, mermaid, dot) útjai abszolútak maradnak; a szövegesekben a gyökér egyszer áll.
        let machine = crate::query::format::is_machine_format(&self.format)
            && !self.body
            && self.lines.is_none()
            && self.strings.is_none()
            && self.const_filter.is_none();
        if machine {
            // a json / jsonl a `parseErrors` mezőben jelzi; a mermaid / dot gépi kimenet, nincs záró sor
            write!(out, "{text}")?;
        } else {
            let mut text = text;
            // `.vue` outline: a `<style>` blokkok és szelektoraik (a gráf nem tárolja)
            if self.format == "outline"
                && !self.body
                && self.lines.is_none()
                && self.strings.is_none()
                && self.grep.is_none()
                && selectors.items.iter().all(|s| s.method.is_none())
                && scope.extension().is_some_and(|e| e == "vue")
                && let Ok(source) = std::fs::read_to_string(&scope)
            {
                text.push_str(&crate::uses::styles::vue_outline(&source));
            }
            let trailer = parse_trailer(&engine, &rows, &text, false);
            text.push_str(&trailer);
            text.push_str(&self.skipped_dirs_footer(engine.root(), &selectors));
            write!(out, "{}", engine.relativize(&text))?;
        }
        Ok(strict_code(&engine))
    }
}

impl ShowCommand {
    /// `--strings` mappán: egysoros lábléc a `.gitignore` miatt kihagyott almappákról (a megadott út explicit
    /// megadva bekerülne). Üres, ha nincs ilyen, nem `--strings`, vagy a keresés nem mappára szólt; legfeljebb 3 név.
    fn skipped_dirs_footer(&self, root: &std::path::Path, selectors: &SelectorSet) -> String {
        if self.strings.is_none() || self.body || self.lines.is_some() {
            return String::new();
        }
        let walker = crate::io::FileWalker::for_extensions(Vec::new());
        let mut skipped: Vec<String> = Vec::new();
        for selector in &selectors.items {
            let dir = if selector.file.is_dir() {
                selector.file.clone()
            } else {
                root.join(&selector.file)
            };
            if selector.method.is_some() || !dir.is_dir() {
                continue;
            }
            let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
            for found in walker.ignored_dirs(&dir) {
                let shown = found.strip_prefix(&base).unwrap_or(&found);
                skipped.push(shown.to_string_lossy().replace('\\', "/"));
            }
        }
        skipped.sort();
        skipped.dedup();
        let count = skipped.len();
        if count == 0 {
            return String::new();
        }
        let mut names = skipped
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        if count > 3 {
            names.push_str(", …");
        }
        let lang = crate::i18n::lang();
        if count == 1 {
            crate::tfl!(
                lang,
                "(skipped 1 gitignored dir: {} — pass the path to include)\n",
                "(kihagyott 1 gitignore-olt mappa: {} — add meg az utat a bevonásához)\n",
                names
            )
        } else {
            crate::tfl!(
                lang,
                "(skipped {} gitignored dirs: {} — pass the path to include)\n",
                "(kihagyott {} gitignore-olt mappa: {} — add meg az utat a bevonásához)\n",
                count,
                names
            )
        }
    }

    /// A `--category` első ismeretlen neve hibaként (`Unknown category: … (known: …)`); az üres tagok (`a,,b`) kimaradnak.
    fn unknown_category(&self) -> Option<crate::error::CallgraphError> {
        let unknown = self.category.as_deref()?.iter().find(|name| {
            !name.is_empty() && !crate::model::KNOWN_CATEGORIES.contains(&name.as_str())
        })?;
        Some(crate::error::CallgraphError::Usage(
            crate::query::hint::unknown_category(
                crate::i18n::lang(),
                unknown,
                &crate::model::KNOWN_CATEGORIES,
            ),
        ))
    }

    /// A projekt-szintű gráf-nézet (`--format arch` / `unused` / `clusters`, mappa-`hotspots`) gyors útja, ha más kapcsoló nem
    /// szól bele (`--grep`, `--category`, `--depth`, réteg-kapcsolók, `--body` …, metódus-szelektor): a kimenet a
    /// hívásgráfból jön, a lekérdezett fájlok sorai nem kellenek — a hatókör csak ellenőrzött (ugyanazok a hibák és
    /// ugyanaz a záró `⚠` sor, mint a teljes lekérdezésnél), a fájlok teljes rekordja nem töltődik be és nem másolódik.
    /// `None`: a szokásos út dolga (más kapcsoló, fájl-szintű `hotspots`, vagy a gráf-nézet nem adott választ).
    fn plain_graph_view(
        &self,
        selectors: &SelectorSet,
        out: &mut dyn Write,
        err: &mut dyn Write,
    ) -> Result<Option<i32>> {
        let plain = matches!(
            self.format.as_str(),
            "arch" | "unused" | "hotspots" | "clusters" | "risks"
        ) && self.grep.is_none()
            && self.category.is_none()
            && self.depth <= 1
            && !self.layers.any()
            && !self.body
            && self.lines.is_none()
            && self.strings.is_none()
            && self.const_filter.is_none()
            && !selectors.selected
            && selectors.items.iter().all(|s| s.method.is_none());
        if !plain {
            return Ok(None);
        }
        let engine = QueryEngine::new(self.project.as_deref(), self.label.clone())
            .use_project_graph(true)
            .use_slim_rows(true);
        // a `hotspots` csak mappán gráf-nézet: fájlon a fájl-szintű formázó dolga (annak a teljes rekord kell)
        if self.format == "hotspots"
            && !selectors
                .items
                .iter()
                .any(|s| engine.root().join(&s.file).is_dir())
        {
            return Ok(None);
        }
        // a tárolt hívásgráf olvasása a háttérben indul, amíg a hatókör tényei betöltődnek (nem létező útnál nem:
        // ott a hiba jön, tároló nélkül)
        if selectors
            .items
            .iter()
            .all(|s| engine.root().join(&s.file).exists())
        {
            crate::algo::project::prefetch(engine.root());
        }
        let first = match engine.check_scope(selectors) {
            Ok(first) => first,
            Err(error) => return Self::report(err, error).map(Some),
        };
        let view = {
            let _timing = crate::timing::span("graph_view");
            self.graph_view(engine.root(), selectors)
        };
        let Some(rendered) = view else {
            return Ok(None);
        };
        let mut text = match rendered {
            Ok(value) => value,
            Err(error) => return Self::report(err, error).map(Some),
        };
        let trailer = trailer_with(&engine, first.as_deref(), &text, false);
        text.push_str(&trailer);
        text.push_str(&self.skipped_dirs_footer(engine.root(), selectors));
        write!(out, "{}", engine.relativize(&text))?;
        Ok(Some(strict_code(&engine)))
    }

    /// A projekt-szintű nézetek (a hívásgráfból): `--format arch`, `--format unused`, `--format clusters` (funkció-szeletek), és a mappa `--format hotspots`-ja (PageRank). `None`:
    /// a szokásos, fájl-szintű formázó dolga (egy fájl, `--body` / `--lines`…, vagy a gráf nem olvasható).
    fn graph_view(
        &self,
        root: &std::path::Path,
        selectors: &SelectorSet,
    ) -> Option<Result<String>> {
        if self.body
            || self.lines.is_some()
            || self.strings.is_some()
            || self.const_filter.is_some()
        {
            return None;
        }
        let lang = crate::i18n::lang();
        let files: Vec<PathBuf> = selectors.items.iter().map(|s| s.file.clone()).collect();
        let scope = crate::algo::project::Scope::from_paths(root, &files);
        match self.format.as_str() {
            "arch" => Some(Ok(crate::algo::arch::run(root, &scope, lang, self.full)
                .unwrap_or_else(|| {
                    crate::tfl!(
                        lang,
                        "arch: the project call graph is not available\n",
                        "arch: a projekt hívásgráfja nem olvasható\n"
                    )
                }))),
            "unused" => Some(Ok(crate::algo::unused::run(root, &scope, lang, self.full)
                .unwrap_or_else(|| {
                    crate::tfl!(
                        lang,
                        "unused: the project call graph is not available\n",
                        "unused: a projekt hívásgráfja nem olvasható\n"
                    )
                }))),
            "clusters" => Some(Ok(crate::algo::cluster::run(root, &scope, lang, self.full)
                .unwrap_or_else(|| {
                    crate::tfl!(
                        lang,
                        "clusters: the project call graph is not available\n",
                        "clusters: a projekt hívásgráfja nem olvasható\n"
                    )
                }))),
            "risks" => Some(Ok(crate::algo::risks::run(root, &scope, lang, self.full)
                .unwrap_or_else(|| {
                    crate::tfl!(
                        lang,
                        "risks: the project call graph is not available\n",
                        "risks: a projekt hívásgráfja nem olvasható\n"
                    )
                }))),
            "hotspots"
                if selectors
                    .items
                    .iter()
                    .any(|s| s.method.is_none() && root.join(&s.file).is_dir()) =>
            {
                // `--limit N` / `--full`: a leghosszabb függvények szakasza is
                let longest = (self.full || self.limit.is_some()).then(|| {
                    self.limit
                        .unwrap_or(crate::algo::centrality::DEFAULT_LONGEST)
                });
                crate::algo::centrality::run(root, &scope, lang, longest).map(Ok)
            }
            _ => None,
        }
    }

    fn render(&self, rows: &[crate::query::QueryResult]) -> Result<String> {
        if self.body {
            // `--body … --lines a-b`: a metódus(ok) sávba eső sorai, nem a fájlé
            let range = match &self.lines {
                Some(value) => Some(
                    parse_lines(value)
                        .ok_or_else(|| crate::error::CallgraphError::Usage(lines_error(value)))?,
                ),
                None => None,
            };
            let text = FormatterRegistry::format_body(rows, self.body_mode, range);
            return Ok(OutputLimit::from_env(self.full)
                .with_value(self.limit)
                .body(text));
        }
        if let Some(value) = &self.lines {
            let Some(range) = parse_lines(value) else {
                return Err(crate::error::CallgraphError::Usage(lines_error(value)));
            };
            return FormatterRegistry::format_with("lines", rows, Some(range), None);
        }
        if let Some(filter) = &self.strings {
            return FormatterRegistry::format_strings(rows, filter, self.limit, self.tests);
        }
        if let Some(filter) = &self.const_filter {
            return FormatterRegistry::format_with("const", rows, None, Some(filter));
        }
        if self.format == "layout" {
            return Ok(FormatterRegistry::format_layout(
                rows,
                self.depth,
                self.full,
                self.project
                    .as_ref()
                    .and_then(|p| p.canonicalize().ok())
                    .as_deref(),
            ));
        }
        FormatterRegistry::format(&self.format, rows)
    }

    /// `--lines` mellett csak `__top__` / `__module__` szelektorok: a fájlok útja a szelektor nélkül (a sáv a fájlé —
    /// a Vue-nak nincs is `__top__`-ja). Más esetben `None`.
    fn top_with_lines(&self) -> Option<Vec<PathBuf>> {
        self.lines.as_ref()?;
        let mut paths = Vec::with_capacity(self.paths.len());
        for path in &self.paths {
            let text = path.to_string_lossy();
            let (file, method) = text.split_once("::")?;
            if file.is_empty() || !crate::query::format::top_level::is_pseudo_name(method) {
                return None;
            }
            let file = PathBuf::from(file);
            if !paths.contains(&file) {
                paths.push(file);
            }
        }
        (!paths.is_empty()).then_some(paths)
    }

    /// Regisztrált nyelv nélküli, kifejezetten megadott szövegfájl(ok): `--lines a-b`, `--strings` / `--grep`, különben
    /// fejléc (név, sorszám, minimális outline) és `--lines` tipp. `None`: nem ilyen kérés — a szokásos út megy tovább.
    fn plain_text(&self, out: &mut dyn Write, err: &mut dyn Write) -> Result<Option<i32>> {
        let wanted = self.lines.is_some()
            || self.strings.is_some()
            || self.grep.is_some()
            || (!self.body && self.format == "outline" && self.category.is_none());
        if !wanted || self.const_filter.is_some() {
            return Ok(None);
        }
        let Some(found) = plain_text::resolve(&self.paths, self.project.as_deref()) else {
            return Ok(None);
        };
        let mut files = Vec::with_capacity(found.len());
        for (name, path) in &found {
            match plain_text::read(name, path) {
                Ok(file) => files.push(file),
                Err(error) => return Self::report(err, error).map(Some),
            }
        }
        let text = if let Some(value) = &self.lines {
            let Some(range) = parse_lines(value) else {
                let error = crate::error::CallgraphError::Usage(lines_error(value));
                return Self::report(err, error).map(Some);
            };
            plain_text::lines(&files, range)
        } else if let Some(filter) = self.strings.as_deref().or(self.grep.as_deref()) {
            plain_text::search(&files, filter, self.full)
        } else {
            files
                .iter()
                .map(|file| plain_text::header(file, self.full))
                .collect()
        };
        write!(out, "{text}")?;
        Ok(Some(0))
    }

    /// `show <cél>... --notes <minta>`: a célok alatti, a mintára illeszkedő jegyzetek (`root:` konvencióval).
    fn search_notes(&self, pattern: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32> {
        let engine = QueryEngine::new(self.project.as_deref(), self.label.clone());
        let root = engine.root();
        let text = crate::notes::NoteFilter::new(root, &self.paths, Some(pattern))
            .and_then(|filter| crate::notes::search_text(root, &filter, crate::i18n::lang()));
        match text {
            Ok(text) => {
                write!(out, "{}", engine.relativize(&text))?;
                Ok(0)
            }
            Err(error) => Self::report(err, error),
        }
    }

    /// A sorok elég-e a szűkített tényekből (`facts.bin`): a `--grep` (a `--grep … --body` kivételével) és a
    /// `--strings` / `--const` csak azok mezőit olvassa; minden más nézet a teljes rekordot kapja.
    fn slim_rows(&self) -> bool {
        if self.grep.is_some() {
            return !(self.body && self.depth <= 1);
        }
        !self.body
            && self.lines.is_none()
            && (self.strings.is_some() || self.const_filter.is_some())
    }

    /// A hiba a hibakimenetre; a kilépési kód 2 a felhasználói hibáknál (hibás kapcsoló / rétegnév, nem létező vagy
    /// nem támogatott fájl — a burok ezeket nem naplózza hibaként), 1 a belső hibáknál (olvasás, írás, JSON).
    fn report(err: &mut dyn Write, error: crate::error::CallgraphError) -> Result<i32> {
        use crate::error::CallgraphError as E;
        let code = match &error {
            E::Usage(_) | E::Unsupported(_) | E::Generated(_) | E::Binary(_) | E::Excluded(_) => 2,
            E::Read { .. } | E::Write(_) | E::Json(_) => 1,
        };
        match error {
            E::Usage(message) => writeln!(err, "{message}")?,
            other => writeln!(err, "{other}")?,
        }
        Ok(code)
    }
}

/// A kimenet záró `⚠` sora, ha a lekérdezés beolvasott fájljai közül valamelyik szintaktikai hibás. Egyetlen fájl
/// nézeténél (nem `--grep`) elmarad, ha a fájl `⚠` sora már a kimenetben van (a `FILE` sor alatt); ha a
/// kimenet-korlát vagy a nézet elhagyta (metódus-index, `--body`, `--lines`, üres `flow`), itt pótolja.
fn parse_trailer(
    engine: &QueryEngine,
    rows: &[crate::query::QueryResult],
    text: &str,
    grep: bool,
) -> String {
    // egyetlen sornál: a fájl első hiba-sora (ha a kimenet már tartalmazza, a záró sor nem ismétli)
    let first = match rows {
        [row] if !engine.parse_issues().is_empty() => {
            crate::query::format::parse_error_lines(&row.graph, crate::i18n::lang())
                .lines()
                .next()
                .map(str::to_owned)
        }
        _ => None,
    };
    trailer_with(engine, first.as_deref(), text, grep)
}

/// A `parse_trailer` a sorok nélkül: `first` az egyetlen lekérdezett fájl első hiba-sora (több fájlnál `None`).
fn trailer_with(engine: &QueryEngine, first: Option<&str>, text: &str, grep: bool) -> String {
    let warnings = engine.warnings();
    let mut trailer = String::new();
    if !warnings.is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            trailer.push('\n');
        }
        for line in &warnings {
            trailer.push_str(line);
            trailer.push('\n');
        }
    }
    let issues = engine.parse_issues();
    if issues.is_empty() {
        return trailer;
    }
    let lang = crate::i18n::lang();
    if !grep
        && issues.len() == 1
        && first.is_some_and(|line| !line.is_empty() && text.contains(line))
    {
        return trailer;
    }
    if trailer.is_empty() && !text.is_empty() && !text.ends_with('\n') {
        trailer.push('\n');
    }
    trailer.push_str(&crate::query::format::parse_trailer(&issues, lang));
    trailer
}

/// A sikeres futás kilépési kódja: `--strict` / `CALLGRAPH_STRICT=1` mellett 3, ha egy beolvasott fájl szintaktikai
/// hibás (a kimenet ugyanaz).
fn strict_code(engine: &QueryEngine) -> i32 {
    crate::cli::strict::exit_code(!engine.parse_issues().is_empty())
}

/// A `--lines` értéke: `a-b`, `a` (egy sor) vagy `a-` (a fájl végéig); a végpont a formázóban a fájl hosszára vágódik.
/// Elfogadja a gyakori változatokat is: `L120-L140`, `120:140`, `120..140`, `120–140`, `120 - 140`.
fn parse_lines(value: &str) -> Option<(u32, u32)> {
    let value = value.trim();
    // az elválasztó egységesen `-` (`:`, `..`, en/em dash)
    let normalized = value
        .replace("..", "-")
        .replace([':', '\u{2013}', '\u{2014}'], "-");
    let number = |part: &str| {
        let part = part.trim();
        let part = part
            .strip_prefix('L')
            .or_else(|| part.strip_prefix('l'))
            .unwrap_or(part);
        part.trim().parse::<u32>().ok()
    };
    let (start, end) = match normalized.split_once('-') {
        Some((start, end)) if end.trim().is_empty() => (start, None),
        Some((start, end)) => (start, Some(end)),
        None => (normalized.as_str(), Some(normalized.as_str())),
    };
    let start = number(start).filter(|start| *start > 0)?;
    let end = match end {
        Some(end) => number(end)?,
        None => u32::MAX,
    };
    (end >= start).then_some((start, end))
}

fn lines_error(value: &str) -> String {
    // Az [error-id] sort a callgraph-burok (R6g) teszi hozzá, mint a többi hibánál.
    crate::tf!(
        "--lines takes <n>-<m>, <n> or <n>- (got: {value}), e.g. --lines 120-140",
        "A --lines alakja: <n>-<m>, <n> vagy <n>- (kaptam: {value}), pl. --lines 120-140"
    )
}

/// Regisztrált nyelv nélküli szövegfájlok (TOML, YAML, `.env`, Dockerfile, …): a `--lines`, a `--strings` /
/// `--grep` és a fejléc + minimális outline — gráf nélkül, közvetlenül a fájlból (csak kifejezetten megadott fájlra).
mod plain_text {
    use std::fmt::Write as _;
    use std::path::{Path, PathBuf};

    use crate::error::{CallgraphError, Result};

    /// Ennyi találat / outline-sornál vág a kimenet (`--full`: nincs vágás).
    const CAP: usize = 100;
    /// Egy találat- vagy outline-sor legfeljebb ennyi karakter.
    const LINE_CAP: usize = 160;

    /// Egy beolvasott szövegfájl: a megadott név és a tartalom.
    pub(super) struct TextFile {
        pub name: String,
        pub text: String,
    }

    /// A megadott utak (név, valódi út), ha mindegyik létező fájl regisztrált nyelv nélkül (a `<projekt>/<út>` is
    /// jó); különben `None`: a szokásos út megy tovább.
    pub(super) fn resolve(
        paths: &[PathBuf],
        project: Option<&Path>,
    ) -> Option<Vec<(String, PathBuf)>> {
        if paths.is_empty() {
            return None;
        }
        let registry = crate::lang::LanguageRegistry::with_defaults();
        let mut found = Vec::with_capacity(paths.len());
        for path in paths {
            let real = if path.is_file() {
                path.clone()
            } else {
                project
                    .map(|root| root.join(path))
                    .filter(|joined| joined.is_file())?
            };
            if registry.for_path(&real).is_some() {
                return None;
            }
            found.push((path.to_string_lossy().into_owned(), real));
        }
        Some(found)
    }

    /// A fájl beolvasása: bináris tartalomra `Binary`, nem UTF-8 szövegre rövid olvasási hiba.
    pub(super) fn read(name: &str, path: &Path) -> Result<TextFile> {
        let bytes = std::fs::read(path).map_err(|source| CallgraphError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        if crate::lang::filetype::looks_binary(&bytes) {
            return Err(CallgraphError::Binary(path.to_path_buf()));
        }
        let text = String::from_utf8(bytes).map_err(|_| CallgraphError::Read {
            path: path.to_path_buf(),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                crate::t!("not UTF-8 text", "nem UTF-8 szöveg"),
            ),
        })?;
        // a `.env*` értékei titkok: a `--lines`, a keresés és a fejléc is csak a maszkolt szöveget látja
        let text = if crate::io::envfile::is_env_file(&path.to_string_lossy()) {
            crate::io::envfile::mask_text(&text)
        } else {
            text
        };
        Ok(TextFile {
            name: name.to_owned(),
            text,
        })
    }

    /// `--lines a-b`: a számozott sorok, mint a kód-fájlok `--lines` kimenete (`a-` = a fájl végéig).
    pub(super) fn lines(files: &[TextFile], (start, end): (u32, u32)) -> String {
        let mut out = String::new();
        for file in files {
            let all: Vec<&str> = file.text.lines().collect();
            let count = u32::try_from(all.len()).unwrap_or(u32::MAX);
            let end = if end == u32::MAX {
                count.max(start)
            } else {
                end
            };
            writeln!(
                out,
                "FILE  {}  L{start}-{end}{}",
                file.name,
                crate::io::protect_mark(&file.name)
            )
            .unwrap();
            for number in start..=end.min(count) {
                if let Some(line) = all.get(number as usize - 1) {
                    writeln!(out, "{number:>6}  {line}").unwrap();
                }
            }
        }
        out
    }

    /// `--strings` / `--grep`: a mintát tartalmazó sorok (kis-/nagybetűtől függetlenül; regex-jelű mintánál regex is).
    pub(super) fn search(files: &[TextFile], pattern: &str, full: bool) -> String {
        let needle = pattern.to_lowercase();
        let regex = pattern
            .contains(['|', '^', '$', '(', ')', '[', ']', '\\', '*', '+', '?', '{'])
            .then(|| {
                regex::RegexBuilder::new(pattern)
                    .case_insensitive(true)
                    .build()
                    .ok()
            })
            .flatten();
        let (mut hits, mut shown) = (0usize, 0usize);
        let mut out = String::new();
        for file in files {
            let mut titled = false;
            for (index, line) in file.text.lines().enumerate() {
                let hit = line.to_lowercase().contains(&needle)
                    || regex.as_ref().is_some_and(|re| re.is_match(line));
                if !hit {
                    continue;
                }
                hits += 1;
                if !full && shown >= CAP {
                    continue;
                }
                shown += 1;
                if !titled {
                    writeln!(
                        out,
                        "FILE  {}{}",
                        file.name,
                        crate::io::protect_mark(&file.name)
                    )
                    .unwrap();
                    titled = true;
                }
                writeln!(out, "  L{} {}", index + 1, clip(line.trim())).unwrap();
            }
        }
        if hits == 0 {
            return crate::t!("(no matches)\n", "(nincs találat)\n").to_owned();
        }
        if hits > shown {
            let more = hits - shown;
            out.push_str(&crate::tf!(
                "  … +{more} more (--full shows all)\n",
                "  … még {more} (a --full mindet kiírja)\n"
            ));
        }
        out
    }

    /// A fájl fejléce: név, sorszám, a minimális outline (ha van) és a `--lines` tipp.
    pub(super) fn header(file: &TextFile, full: bool) -> String {
        let mut out = String::new();
        writeln!(
            out,
            "FILE  {}  {} lines{}",
            file.name,
            file.text.lines().count(),
            crate::io::protect_mark(&file.name)
        )
        .unwrap();
        let entries = outline_entries(&file.name, &file.text);
        let shown = if full { entries.len() } else { CAP };
        for (line, label) in entries.iter().take(shown) {
            writeln!(out, "  L{line} {}", clip(label)).unwrap();
        }
        if entries.len() > shown {
            let more = entries.len() - shown;
            writeln!(out, "  … +{more}").unwrap();
        }
        out.push_str(crate::t!(
            "(plain text, no language: --lines a-b prints lines, --strings <text> searches)\n",
            "(sima szöveg, nincs nyelv: a --lines a-b kiírja a sorokat, a --strings <szöveg> keres)\n"
        ));
        out
    }

    /// Minimális outline a fájlnév / kiterjesztés szerint: TOML `[szakasz]`, YAML felső szintű kulcs, Markdown `#`
    /// címsor, JSON-szerű felső szintű kulcs, Dockerfile `FROM`; más fájlra üres. `(sorszám, felirat)` párok.
    fn outline_entries(name: &str, text: &str) -> Vec<(usize, String)> {
        let lower = name.to_ascii_lowercase();
        let file = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
        let ext = file.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
        let mut out = Vec::new();
        let mut fenced = false;
        for (index, line) in text.lines().enumerate() {
            let number = index + 1;
            match ext {
                "toml" if line.starts_with('[') => {
                    let head = line.split(" #").next().unwrap_or(line).trim_end();
                    if head.ends_with(']') {
                        out.push((number, head.to_owned()));
                    }
                }
                "yml" | "yaml" => {
                    let first = line.chars().next();
                    if first.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '"' | '\''))
                        && let Some((key, rest)) = line.split_once(':')
                        && (rest.is_empty() || rest.starts_with(' '))
                    {
                        out.push((number, format!("{}:", key.trim_matches(['"', '\'']))));
                    }
                }
                "md" | "markdown" | "mdx" => {
                    if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~")
                    {
                        fenced = !fenced;
                    } else if !fenced {
                        let hashes = line.chars().take_while(|c| *c == '#').count();
                        if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
                            out.push((number, line.trim_end().to_owned()));
                        }
                    }
                }
                "json" | "jsonc" | "json5" => {
                    let indented = line.strip_prefix("  ").or_else(|| line.strip_prefix('\t'));
                    if let Some(rest) = indented.and_then(|rest| rest.strip_prefix('"'))
                        && let Some((key, after)) = rest.split_once('"')
                        && after.trim_start().starts_with(':')
                    {
                        out.push((number, format!("{key}:")));
                    }
                }
                _ => {
                    if file.starts_with("dockerfile")
                        && line.len() > 5
                        && line.is_char_boundary(5)
                        && line[..5].eq_ignore_ascii_case("from ")
                    {
                        out.push((number, line.trim().to_owned()));
                    }
                }
            }
        }
        out
    }

    /// A sor a `LINE_CAP` karakterre vágva.
    fn clip(line: &str) -> String {
        if line.chars().count() <= LINE_CAP {
            return line.to_owned();
        }
        let mut cut: String = line.chars().take(LINE_CAP).collect();
        cut.push('…');
        cut
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn file(name: &str, text: &str) -> TextFile {
            TextFile {
                name: name.to_owned(),
                text: text.to_owned(),
            }
        }

        #[test]
        fn toml_outline_lists_the_section_headers_with_line_numbers() {
            let text =
                "[package]\nname = \"x\"\n\n[[bin]] # main\nlist = [\n  [1],\n]\n[dependencies]\n";
            let entries = outline_entries("Cargo.toml", text);
            assert_eq!(
                entries,
                vec![
                    (1, "[package]".to_owned()),
                    (4, "[[bin]]".to_owned()),
                    (8, "[dependencies]".to_owned())
                ]
            );
        }

        #[test]
        fn yaml_outline_lists_only_top_level_keys() {
            let text = "# c\nname: ci\non:\n  push:\n    - a\njobs:\n  build: {}\n";
            let keys: Vec<_> = outline_entries("a.yml", text)
                .into_iter()
                .map(|(line, label)| format!("{line}{label}"))
                .collect();
            assert_eq!(keys, ["2name:", "3on:", "6jobs:"]);
        }

        #[test]
        fn markdown_outline_skips_fenced_code() {
            let text = "# Title\n```\n# not a heading\n```\n## Part\n#nospace\n";
            let entries = outline_entries("a.mdx", text);
            assert_eq!(
                entries,
                vec![(1, "# Title".to_owned()), (5, "## Part".to_owned())]
            );
        }

        #[test]
        fn json_outline_lists_top_level_keys_and_unknown_files_have_none() {
            let text = "{\n  \"name\": 1,\n  \"deps\": {\n    \"x\": 2\n  }\n}\n";
            let keys: Vec<_> = outline_entries("a.jsonc", text)
                .into_iter()
                .map(|(line, _)| line)
                .collect();
            assert_eq!(keys, [2, 3]);
            assert!(outline_entries("notes.txt", "[a]\n# b\n").is_empty());
            assert_eq!(outline_entries("Dockerfile", "FROM rust\nRUN x\n").len(), 1);
        }

        #[test]
        fn lines_are_numbered_like_code_files_and_open_ended_ranges_stop_at_the_end() {
            let files = [file("a.txt", "one\ntwo\nthree\n")];
            let out = lines(&files, (2, 3));
            assert!(out.starts_with("FILE  a.txt  L2-3"), "{out}");
            assert!(out.contains("     2  two\n     3  three\n"), "{out}");
            assert!(lines(&files, (3, u32::MAX)).contains("L3-3"));
            assert!(!lines(&files, (1, 4_000_000_000)).contains("four"));
        }

        #[test]
        fn search_finds_lines_case_insensitively_and_by_regex() {
            let files = [file("a.env", "KEY=1\nNeedle=2\nother\n")];
            let out = search(&files, "needle", false);
            assert!(
                out.contains("FILE  a.env") && out.contains("  L2 Needle=2"),
                "{out}"
            );
            assert!(search(&files, "^key=\\d$", false).contains("  L1 KEY=1"));
            let none = search(&files, "absent", false);
            assert!(
                none.contains("no matches") || none.contains("nincs"),
                "{none}"
            );
        }

        #[test]
        fn header_has_the_line_count_and_the_lines_hint() {
            let out = header(&file("Cargo.toml", "[package]\nx = 1\n"), false);
            assert!(out.starts_with("FILE  Cargo.toml  2 lines"), "{out}");
            assert!(
                out.contains("  L1 [package]") && out.contains("--lines"),
                "{out}"
            );
        }
    }
}
