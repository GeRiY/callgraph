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
}
impl ShowCommand {
    /// The `--compact` switch (default off: the output is unchanged).
    pub fn compact(mut self, on: bool) -> Self {
        self.compact = on;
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
        let selectors = match SelectorSet::parse(&self.paths) {
            Ok(value) => value,
            Err(error) => return Self::report(_err, error),
        };
        // ismeretlen `--category`: hiba az ismert nevekkel (nem csendes üres kimenet)
        if let Some(error) = self.unknown_category() {
            return Self::report(_err, error);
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
        let mut rows =
            match engine.query_filtered(&selectors, self.grep.as_deref(), self.category.as_deref())
            {
                Ok(value) => value,
                Err(error) => return Self::report(_err, error),
            };
        if self.depth > 1 && self.grep.is_none() {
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
            "arch" | "unused" | "hotspots" | "clusters"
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
            "hotspots"
                if selectors
                    .items
                    .iter()
                    .any(|s| s.method.is_none() && root.join(&s.file).is_dir()) =>
            {
                crate::algo::centrality::run(root, &scope, lang).map(Ok)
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
            return FormatterRegistry::format_with("strings", rows, None, Some(filter));
        }
        if let Some(filter) = &self.const_filter {
            return FormatterRegistry::format_with("const", rows, None, Some(filter));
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
