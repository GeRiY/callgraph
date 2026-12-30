//! `outline` formázó (a callgraph alapnézete).

use crate::i18n::Lang;
use crate::model::{Call, FileGraph, Method};
use crate::notes::NoteMarks;
use crate::query::QueryResult;
use crate::query::snippet::{self, SourceLines};
use std::fmt::Write as _;

use super::Formatter;

pub struct Outline;
impl Formatter for Outline {
    fn format(&self, rows: &[QueryResult], lang: Lang) -> String {
        render(rows, lang, None, None, false)
    }
}

/// A `--grep` outline: mint az `outline`, plusz metódusonként a találat-hívások helye és forrássora
/// (`L25 │ $this->run($x)`, interfészen át illesztettnél `L25 via Resolver │ …`).
pub struct GrepOutline;
impl Formatter for GrepOutline {
    fn format(&self, rows: &[QueryResult], lang: Lang) -> String {
        grep_outline(rows, lang, &SourceLines::default(), None)
    }
}

/// Az attribútum-előtag legfeljebb ennyi karakter egy sorban (`…` a vágásnál).
const ATTR_CAP: usize = 60;
/// A `--grep` outline a megadott forrássor-tárral (a projekt-gráf tárolt hívás-soraival előtöltve is lehet);
/// `marks`: a jegyzet-jelölők (`  📝 N`) a `FILE` és a metódus-sorok végén.
pub(crate) fn grep_outline(
    rows: &[QueryResult],
    lang: Lang,
    source: &SourceLines,
    marks: Option<&NoteMarks>,
) -> String {
    render(rows, lang, Some(source), marks, false)
}

fn render(
    rows: &[QueryResult],
    lang: Lang,
    source: Option<&SourceLines>,
    marks: Option<&NoteMarks>,
    compact: bool,
) -> String {
    // the `FILE` header delimits the files: no separator, no closing tip
    rows.iter()
        .map(|row| outline(row, lang, source, marks, compact))
        .collect::<Vec<_>>()
        .concat()
}

/// Ennyi teszt-függvény fölött a csupa tesztes konténer tagjai egy `N tests` sorba vonódnak.
const COLLAPSE_TESTS: usize = 3;

fn outline(
    row: &QueryResult,
    lang: Lang,
    source: Option<&SourceLines>,
    marks: Option<&NoteMarks>,
    compact: bool,
) -> String {
    let g = &row.graph;
    let notes: &[crate::notes::Note] = marks.map_or(&[], |marks| marks.of(&g.file));
    let mut s = String::new();
    writeln!(
        s,
        "FILE  {}{}{}{}",
        g.file,
        g.namespace
            .as_ref()
            .map(|n| format!("  NS:{n}"))
            .unwrap_or_default(),
        crate::notes::mark(crate::notes::file_count(notes)),
        crate::io::protect_mark(&g.file)
    )
    .unwrap();
    // szintaktikai hiba: közvetlenül a FILE sor alatt (hiba nélkül nincs sor)
    s.push_str(&super::parse_error_lines(g, lang));
    // Inertia-oldal: egy sor a render-helyekkel (kötések / render-hely nélkül nincs sor)
    if let Some(by) = row.inertia.as_ref().and_then(|i| i.rendered_by(&g.file)) {
        writeln!(s, "{}{by}", lang.pick("rendered by: ", "renderelő: ")).unwrap();
    }
    // nyelvfájl / stíluslap: a kapcsolatok összegzése (nincs mit mondani: nincs sor)
    if let Some(text) = row.crossref_header(lang) {
        writeln!(s, "{text}").unwrap();
    }
    // Livewire: a component class's template and uses, a template's class and `wire:` findings
    for text in row.livewire_header(lang) {
        writeln!(s, "{text}").unwrap();
    }
    // jegyzetek (PILOT): fájl-jegyzetek, és a nem listázott (konténer nélküli) függvényeiké
    crate::notes::file_lines(&mut s, &row.notes);
    crate::notes::unlisted_lines(&mut s, &row.notes, g);
    // a szabványkönyvtári / beépített hívások (`native_*`) alapból elmaradnak; a `--grep` nézetben (a találat
    // maga is lehet ilyen) és a `--full` / szűrt sorokon (`std_calls`) megmaradnak
    let show_std = row.std_calls || source.is_some();
    if g.containers.is_empty() {
        super::outline_procedural::procedural(row, &mut s, lang, source, show_std);
        return s;
    }
    let mut hidden: Vec<String> = Vec::new();
    // a jegyzetek / megjegyzések szövege csak a `--full`, a `--grep` nézet és a kijelölt metódusok alatt; az
    // alap outline-ban metódusonként egy jelölő (`  📝 2  💬 3`), hogy a szerkezet látsszon
    let expand = row.std_calls || source.is_some() || row.methods.is_some();
    let mut folded = Folded::default();
    // a Vue `defineProps<X>()` interfésze nem külön konténer (a komponens props-listája ugyanezt mondja)
    let visible = g
        .containers
        .iter()
        .filter(|c| !super::outline_members::is_props_duplicate(g, c));
    for c in visible {
        let extends = c
            .extends
            .as_ref()
            .filter(|e| !e.is_empty())
            .map(|e| format!(" extends {}", e.join(", ")))
            .unwrap_or_default();
        let implements = c
            .implements
            .as_ref()
            .filter(|e| !e.is_empty())
            .map(|e| format!(" implements {}", e.join(", ")))
            .unwrap_or_default();
        let traits = c
            .traits
            .as_ref()
            .filter(|e| !e.is_empty())
            .map(|e| format!(" uses {}", e.join(", ")))
            .unwrap_or_default();
        let mut methods: Vec<_> = g
            .methods
            .iter()
            .filter(|m| g.owns(c, m.container.as_deref(), m.line))
            .filter(|m| row.methods.as_ref().is_none_or(|ms| ms.contains(&m.name)))
            .filter(|m| {
                row.methods.is_some() || g.closure_of(m.container.as_deref(), &m.name).is_none()
            })
            .collect();
        methods.sort_by_key(|m| m.line);
        // csupa teszt-függvényű konténer (Rust `mod tests`): `[tests]` jelölés; kijelölés nélkül, ha sok a teszt,
        // a tagok egy `N tests` sorba vonva
        let test_module =
            !methods.is_empty() && methods.iter().all(|m| m.kind.as_deref() == Some("test"));
        let collapsed = test_module && row.methods.is_none() && methods.len() >= COLLAPSE_TESTS;
        let tests_mark = if test_module { " [tests]" } else { "" };
        // PHP-attribútumok az osztály sorának elején (attribútum nélkül nincs előtag)
        let attrs = g.attributes_of("class", None, &c.name, c.line);
        let attr_tag = if attrs.is_empty() {
            String::new()
        } else {
            format!("{} ", crate::model::compact_attributes(attrs, ATTR_CAP))
        };
        writeln!(
            s,
            "{attr_tag}{} {}{}{}{}{tests_mark}  L{}-{}",
            c.kind, c.name, extends, implements, traits, c.line, c.end_line
        )
        .unwrap();
        // Eloquent-modell: a tábla oszlopai a migrációkból, fillable / casts, figyelmeztetések (nem modellnél nincs sor)
        if let Some(laravel) = row.laravel.as_ref() {
            for line in laravel.model_lines(g.namespace.as_deref(), &c.name, lang) {
                writeln!(s, "  {line}").unwrap();
            }
        }
        // package.json / composer.json: a függőség sorának végén a lockban zárolt verzió
        let locks = manifest_locks(row);
        super::outline_members::constants(&mut s, row, c, locks.as_ref(), compact);
        super::outline_members::properties(&mut s, g, c, compact);
        if collapsed {
            if let (Some(first), Some(last)) = (methods.first(), methods.last()) {
                let n = methods.len();
                writeln!(
                    s,
                    "  {}  L{}-{}",
                    ltf!(lang, "{n} tests", "{n} teszt"),
                    first.line,
                    last.end_line.unwrap_or(last.line)
                )
                .unwrap();
            }
            continue;
        }
        // a metódusok blokkjai külön szövegbe: a számozott testvér-sorozatok (`series`) egy sorba vonhatók
        let mut blocks: Vec<(&Method, String)> = Vec::with_capacity(methods.len());
        for m in methods {
            let mut b = String::new();
            method_line(&mut b, m);
            // PHP-attribútumok a metódus-sor elején (`  #[Test] name()  L…`)
            let attrs = g.attributes_of("method", m.container.as_deref(), &m.name, m.line);
            if !attrs.is_empty() && b.starts_with("  ") {
                b.insert_str(
                    2,
                    &format!("{} ", crate::model::compact_attributes(attrs, ATTR_CAP)),
                );
            }
            // React: a custom hook is marked, a function component lists its props
            if super::outline_members::is_react_hook(g, m) {
                b.pop();
                b.push_str(" [hook]\n");
            }
            // a metódus jegyzetei / megjegyzései: kibontva sorok, alapból jelölő a metódus-sor végén
            let comments: Vec<&crate::model::Comment> = g
                .comments
                .iter()
                .filter(|_| !compact)
                .filter(|comment| comment.caller.as_deref() == Some(&m.name))
                .filter(|comment| comment.container.as_deref() == m.container.as_deref())
                .collect();
            // a címkés megjegyzés (`TODO`, `FIXME` …) teendő: alapból is sor marad
            let (tagged, plain): (Vec<_>, Vec<_>) = comments
                .into_iter()
                .partition(|comment| expand || comment.tag.is_some());
            let note_count = if !notes.is_empty() {
                crate::notes::method_count(notes, m.container.as_deref(), &m.name)
            } else if expand {
                0
            } else {
                crate::notes::method_count(&row.notes, m.container.as_deref(), &m.name)
            };
            if note_count > 0 || !plain.is_empty() {
                // a metódus-sor végére (a sorvége elé)
                b.pop();
                b.push_str(&crate::notes::mark(note_count));
                if !plain.is_empty() {
                    write!(b, "  💬 {}", plain.len()).unwrap();
                }
                b.push('\n');
            }
            if expand {
                crate::notes::method_lines(
                    &mut b,
                    &row.notes,
                    m.container.as_deref(),
                    &m.name,
                    "    ",
                );
            } else {
                folded.notes |= note_count > 0;
            }
            folded.comments |= !plain.is_empty();
            if let Some(props) = super::outline_members::component_props(g, m) {
                writeln!(b, "    {props}").unwrap();
            }
            // Laravel route-akció: egy sor a route-okkal (route-tábla / route nélkül nincs sor)
            if let Some(route) = row.laravel.as_ref().and_then(|laravel| {
                laravel.route_line(g.namespace.as_deref(), m.container.as_deref()?, &m.name)
            }) {
                writeln!(b, "    {route}").unwrap();
            }
            // Inertia-űrlapok: a controller-akció alatt a küldő page-fájlok, a küldő függvény alatt az
            // űrlap-szerződés egy sora (kötések / űrlap nélkül nincs sor)
            if let Some(laravel) = row.laravel.as_ref() {
                if let Some(form) = m
                    .container
                    .as_deref()
                    .and_then(|c| laravel.form_line(g.namespace.as_deref(), c, &m.name))
                {
                    writeln!(b, "    {form}").unwrap();
                }
                for form in laravel.form_lines(&g.file, m.container.as_deref(), &m.name, lang) {
                    writeln!(b, "    {form}").unwrap();
                }
            }
            let (listed, skipped) = categories(row, m, lang, show_std);
            hidden.extend(skipped);
            for (category, list) in listed {
                let list = if compact { cap_list(&list) } else { list };
                // Eloquent-reláció: a cél az `orm_relation` sor végén (`belongsToMany → Role`)
                let target = row
                    .laravel
                    .as_ref()
                    .filter(|_| category == "orm_relation")
                    .and_then(|laravel| {
                        laravel.relation_target(
                            g.namespace.as_deref(),
                            m.container.as_deref()?,
                            &m.name,
                        )
                    });
                match target {
                    Some(target) => writeln!(b, "    {category} {list} → {target}"),
                    None => writeln!(b, "    {category} {list}"),
                }
                .unwrap();
            }
            // Vue template: amit olvas és a komponens-tageknek átad (a `--grep` nézetben nem)
            if source.is_none() && m.kind.as_deref() == Some("template") {
                b.push_str(&super::outline_template::lines(g, lang));
            }
            if let Some(lines) = source {
                call_lines(&mut b, row, &method_calls(g, m), lines, lang, "    ");
            }
            // kompakt alakban a megjegyzések (💬) elmaradnak
            for comment in tagged {
                match &comment.tag {
                    Some(tag) => writeln!(b, "    💬 [{tag}] {}", comment.text),
                    None => writeln!(b, "    💬 {}", comment.text),
                }
                .unwrap();
            }
            // a metódus alatt a benne írt closure-ök (a hívásaik a closure saját sorában)
            super::outline_closures::lines(g, m.container.as_deref(), &m.name, 4, lang, &mut b);
            blocks.push((m, b));
        }
        // `--full`, a `--grep` nézet és a kijelölt metódusok: minden tag külön
        if row.std_calls || source.is_some() || row.methods.is_some() {
            for (_, block) in &blocks {
                s.push_str(block);
            }
        } else {
            super::series::write_methods(&mut s, &blocks, true, lang);
        }
    }
    super::outline_procedural::functions(row, &mut s, lang);
    // nagy Rust modulnál az `api` nézet (csak a publikus felület) gyakran jobban illik, mint a teljes outline
    let api = g.file.ends_with(".rs")
        && g.methods.len() >= API_HINT_METHODS
        && !row.std_calls
        && source.is_none()
        && row.methods.is_none();
    std_hidden_line(&mut s, &hidden, lang, api);
    folded.hint(&mut s, lang);
    s
}

/// Az alap outline-ban jelölővé összecsukott jegyzetek / megjegyzések: a fájl végén egy súgó-sor mondja,
/// hogyan kérhető a szövegük.
#[derive(Default)]
struct Folded {
    notes: bool,
    comments: bool,
}

impl Folded {
    fn hint(&self, s: &mut String, lang: Lang) {
        let line = match (self.notes, self.comments) {
            (false, false) => return,
            (true, false) => lang.pick(
                "(📝 N = notes; text: <file>::<method> or --notes \"\")\n",
                "(📝 N = jegyzet; szövege: <fájl>::<metódus> vagy --notes \"\")\n",
            ),
            (false, true) => lang.pick(
                "(💬 N = comments; text: <file>::<method>)\n",
                "(💬 N = megjegyzés; szövege: <fájl>::<metódus>)\n",
            ),
            (true, true) => lang.pick(
                "(📝 N = notes, 💬 N = comments; text: <file>::<method>, notes: --notes \"\")\n",
                "(📝 N = jegyzet, 💬 N = megjegyzés; szövegük: <fájl>::<metódus>, jegyzetek: --notes \"\")\n",
            ),
        };
        s.push_str(line);
    }
}

/// Szabványkönyvtári / beépített hívás kategóriája-e (`native_rust`, `native_php`, `native_js` …): az outline
/// alapból nem sorolja fel (zaj: `len`, `map`, `unwrap_or`, `in_array`), csak a darabszámukat jelzi.
pub(super) fn is_std_category(category: &str) -> bool {
    category.starts_with("native_")
}

/// Ennyi különböző névig a záró sor a neveket mondja (`(+2 std: strtoupper, sum)`), fölötte csak a darabszámot.
const STD_NAMED: usize = 3;

/// Ennyi metódusnál nagyobb Rust fájl outline-jának záró sora az `api` nézetet is említi.
const API_HINT_METHODS: usize = 25;

/// A záró sor, ha nincs elmaradt std-hívás, de az `api` nézet illene a fájlhoz.
const API_HINT: (&str, &str) = (
    "(--format api = public surface only)\n",
    "(--format api = csak a publikus felület)\n",
);

/// A fájl outline-jának záró sora, ha maradtak el szabványkönyvtári / beépített hívások (`hidden`: az elmaradt
/// lista-elemek — metódusonként az egyedi célok; üresnél nincs sor). Legfeljebb három különböző névnél a rövid
/// nevek állnak ott (`(+2 std: strtoupper, sum)`: a `--full` hívás megspórolható), különben a darabszám
/// (`(+N std calls, --full)`).
pub(super) fn std_hidden_line(s: &mut String, hidden: &[String], lang: Lang, api: bool) {
    let n = hidden.len();
    if n == 0 {
        if api {
            s.push_str(lang.pick(API_HINT.0, API_HINT.1));
        }
        return;
    }
    // a rövid név: a fogadó / névtér nélkül (`items.map` → `map`, `std::mem::take` → `take`)
    let mut names: Vec<&str> = hidden
        .iter()
        .map(|name| {
            let name = name.split('(').next().unwrap_or(name.as_str());
            name.rsplit(['.', ':', '\\', '>'])
                .next()
                .filter(|short| !short.is_empty())
                .unwrap_or(name)
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    let tip = if api {
        lang.pick(
            "; --format api = public surface",
            "; --format api = publikus felület",
        )
    } else {
        ""
    };
    if names.len() <= STD_NAMED {
        s.push_str(&format!("(+{n} std: {}{tip})\n", names.join(", ")));
    } else {
        s.push_str(&ltf!(
            lang,
            "(+{n} std calls, --full{tip})\n",
            "(+{n} std hívás, --full{tip})\n"
        ));
    }
}

/// A kompakt alakban egy hívás-lista legfeljebb ennyi célt mutat (a többi `… +N`).
const COMPACT_TARGETS: usize = 8;

/// A lista (`a, b::{c, d}, e`) elemei: a `, ` mentén bontva, a kapcsos zárójelen belüli vesszők kivételével.
fn top_level_parts(list: &str) -> Vec<&str> {
    let bytes = list.as_bytes();
    let mut parts = Vec::new();
    let (mut depth, mut start, mut at) = (0usize, 0usize, 0usize);
    while at < bytes.len() {
        match bytes[at] {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 && bytes.get(at + 1) == Some(&b' ') => {
                parts.push(&list[start..at]);
                start = at + 2;
                at += 1;
            }
            _ => {}
        }
        at += 1;
    }
    parts.push(&list[start..]);
    parts
}

/// A hívás-lista (`a, b, c`) első `COMPACT_TARGETS` eleme, a többi `… +N`.
fn cap_list(list: &str) -> String {
    let parts = top_level_parts(list);
    if parts.len() <= COMPACT_TARGETS + 2 {
        return list.to_owned();
    }
    format!(
        "{}, … +{}",
        parts[..COMPACT_TARGETS].join(", "),
        parts.len() - COMPACT_TARGETS
    )
}

/// Az `outline` kompakt alakja (a `--limit` fölötti kimenet első lépcsője, a metódus-index előtt): megjegyzések
/// nélkül, a hosszú tag-listák tördelve, a hívás-listák legfeljebb nyolc céllal (`… +N`). Minden tag megmarad.
pub(crate) fn compact_outline(rows: &[QueryResult], lang: Lang) -> String {
    render(rows, lang, None, None, true)
}

/// A Markdown-címsor szintje (a szakasz `visibility`-je `h1` … `h6`); más tagnál `None`.
fn heading_level(m: &Method) -> Option<usize> {
    let digits = m.visibility.as_deref()?.strip_prefix('h')?;
    let level = digits.parse::<usize>().ok()?;
    (1..=6).contains(&level).then_some(level)
}

/// A tag neve után `()`, ha hívható; a CSS-szabály / at-szabály, a JSON-kulcs, a Markdown- / HTML-címsor és a
/// HTML `<title>` nem az.
pub(crate) fn parens(m: &Method) -> &'static str {
    let plain = matches!(
        m.kind.as_deref(),
        Some("rule" | "at-rule" | "key" | "title" | "import")
    ) || matches!(
        m.kind.as_deref(),
        Some(
            crate::lang::blade::BLOCK_KIND
                | crate::lang::twig::TEMPLATE_KIND
                | crate::lang::twig::BLOCK_KIND
        )
    ) || heading_level(m).is_some();
    if plain { "" } else { "()" }
}

pub(super) fn method_line(s: &mut String, m: &Method) {
    // HTML belépő-import (`<script src>`, `<link href>`): `import /src/main.ts  L5-5`
    if m.kind.as_deref() == Some(crate::lang::html::IMPORT_KIND) {
        writeln!(
            s,
            "  import {}  L{}-{}",
            m.name,
            m.line,
            m.end_line.unwrap_or(m.line)
        )
        .unwrap();
        return;
    }
    // Twig: `block név  L…` / `macro név(a, b = 1)  L…`
    let twig = match m.kind.as_deref() {
        Some(crate::lang::twig::BLOCK_KIND) => Some(format!("block {}", m.name)),
        Some(crate::lang::twig::MACRO_KIND) => {
            Some(format!("macro {}({})", m.name, m.params.join(", ")))
        }
        _ => None,
    };
    if let Some(label) = twig {
        writeln!(s, "  {label}  L{}-{}", m.line, m.end_line.unwrap_or(m.line)).unwrap();
        return;
    }
    // a HTML `<title>`: a címsorok előtt, saját jelöléssel (`<title> Tervdokumentum  L4-4`)
    if m.kind.as_deref() == Some(crate::lang::html::TITLE_KIND) {
        let end = m.end_line.unwrap_or(m.line);
        writeln!(s, "  <title> {}  L{}-{end}", m.name, m.line).unwrap();
        return;
    }
    // a címsor a szintje szerint behúzva, `#`-jelekkel (`## Docker / build`)
    if let Some(level) = heading_level(m) {
        let indent = "  ".repeat(level - 1);
        let hashes = "#".repeat(level);
        let end = m.end_line.unwrap_or(m.line);
        writeln!(s, "  {indent}{hashes} {}  L{}-{end}", m.name, m.line).unwrap();
        return;
    }
    // a modul-szintű pszeudo-metódus nem hívható cél: rövid címke, `()` nélkül (a hívásai megmaradnak a gráfban)
    if m.name == "__module__" {
        writeln!(
            s,
            "  module-level code  L{}-{}",
            m.line,
            m.end_line.unwrap_or(m.line)
        )
        .unwrap();
        return;
    }
    // Kotlin property-getter: `unread: Int  L5-7 [get]` (nem `unread()`, így elválik egy azonos nevű függvénytől)
    let getter = m.kind.as_deref() == Some(crate::lang::kotlin::GETTER_KIND);
    // `--signatures`: a hívható tagnál `name(params): ret` a `name()` helyett (ha nincs adat, ugyanaz marad)
    let label = if getter {
        match m.return_type.as_deref() {
            Some(ty) => format!("{}: {ty}", m.name),
            None => m.name.clone(),
        }
    } else if crate::cli::signatures::enabled() && !parens(m).is_empty() {
        super::signature::signature(m)
    } else {
        format!("{}{}", m.name, parens(m))
    };
    let test = if m.kind.as_deref() == Some("test") {
        " [test]"
    } else if getter {
        " [get]"
    } else {
        ""
    };
    writeln!(
        s,
        "  {label}  L{}-{}{}{}{test}",
        m.line,
        m.end_line.unwrap_or(m.line),
        if m.is_static { " [static]" } else { "" },
        if m.is_abstract { " [abstract]" } else { "" }
    )
    .unwrap();
}
/// A metódus hívásai (a `categories` szűrőjével).
pub(crate) fn method_calls<'g>(g: &'g FileGraph, m: &Method) -> Vec<&'g Call> {
    g.calls
        .iter()
        .filter(|c| c.caller.as_deref() == Some(&m.name))
        .filter(|c| c.container.as_deref() == m.container.as_deref())
        .filter(|c| c.kind != "closure")
        .collect()
}

/// A hívás kiírt sora: a metódus- / statikus hívás láncban a `->név(` sora (az azonos kezdősorú, azonos nevű hívások
/// sorban egymás utáni előfordulást kapnak); minden más hívásé a tárolt sor.
pub(crate) fn shown_line(source: &SourceLines, file: &str, calls: &[&Call], call: &Call) -> u32 {
    if !matches!(
        call.kind.as_str(),
        "method_call" | "nullsafe_method_call" | "static_call"
    ) {
        return call.line;
    }
    let name = call
        .target
        .rsplit(['>', ':', '.'])
        .next()
        .unwrap_or(&call.target);
    let nth = calls
        .iter()
        .take_while(|c| !std::ptr::eq(**c, call))
        .filter(|c| c.line == call.line && c.kind == call.kind && c.target == call.target)
        .count();
    source.call_line(file, call.line, name, nth)
}

/// A hívások helye soronként egyszer (`L25 [via X] │ kód`); az azonos (és azonos `via`-jú) sorok egy sorba vonva
/// (`L12, L40 │ kód`), legfeljebb `snippet::MAX_PER_METHOD` sor, a többi `… +N more: L55, L61`.
pub(crate) fn call_lines(
    s: &mut String,
    row: &QueryResult,
    calls: &[&Call],
    source: &SourceLines,
    lang: Lang,
    indent: &str,
) {
    // a láncolt hívás sora a hívás tagjáé, nem a lánc kezdősoráé
    let located: Vec<(u32, &Call)> = calls
        .iter()
        .map(|&c| (shown_line(source, &row.graph.file, calls, c), c))
        .collect();
    let mut lines: Vec<u32> = located.iter().map(|(line, _)| *line).collect();
    lines.sort_unstable();
    lines.dedup();
    let sites = snippet::merge(lines.iter().map(|&line| {
        let at = || located.iter().filter(|(l, _)| *l == line).map(|(_, c)| *c);
        let via = at().find_map(|c| row.via_of(c));
        // csak hivatkozásokat tartalmazó sor `(ref)`: a sor többi hívása hívás marad
        let reference = at().all(Call::is_reference);
        (line, (via, reference), source.get(&row.graph.file, line))
    }));
    let (shown, rest) = snippet::cap(sites);
    for site in &shown {
        writeln!(
            s,
            "{indent}{}",
            snippet::sites_line_ref(
                lang,
                &site.lines,
                site.key.1,
                site.key.0,
                site.code.as_deref()
            )
        )
        .unwrap();
    }
    if !rest.is_empty() {
        writeln!(s, "{indent}{}", snippet::more(lang, &rest)).unwrap();
    }
}

/// A metódus hívásai kategóriánként (`external_call`, `a, b`); a csomaghoz rendelt külső hívások külön sorban, a
/// csomag rövid címkéjével a célok előtt (`guzzle: GuzzleHttp\Client::request` — `package_label`).
/// Egy hívás-csoport kulcsa: (kategória, a csomag rövid címkéje).
type CategoryKey = (String, Option<String>);

/// `show_std` nélkül a szabványkönyvtári / beépített hívások (`is_std_category`) kimaradnak; a második elem az így
/// elmaradt egyedi célok (a záró `(+N std …)` sorhoz).
pub(super) fn categories(
    row: &QueryResult,
    m: &Method,
    lang: Lang,
    show_std: bool,
) -> (Vec<(String, String)>, Vec<String>) {
    let g = &row.graph;
    let mut grouped: std::collections::BTreeMap<CategoryKey, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut hidden: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for c in g
        .calls
        .iter()
        .filter(|c| c.caller.as_deref() == Some(&m.name))
        .filter(|c| c.container.as_deref() == m.container.as_deref())
        // a HTML belépő-import sora már a metódus-sor (`import /src/main.ts`)
        .filter(|c| c.kind != crate::lang::html::IMPORT_KIND)
        // a closure-t a befoglalójával összekötő hivatkozás-él nem hívás: a closure-sor adja
        .filter(|c| c.kind != "closure")
    {
        if !show_std && is_std_category(&c.category) {
            hidden.insert(c.resolved.as_deref().unwrap_or(&c.target));
            continue;
        }
        // wire / inject / nav: a hívás-fajta a kategória-oszlopban (`wire RealtimeSocket::onFrame`)
        let column = if matches!(c.kind.as_str(), "wire" | "inject" | "nav") {
            c.kind.clone()
        } else if c.kind == "const_fetch" && c.category == "external_call" {
            // az enum-eset / osztály-konstans olvasása nem hívás: külön sor (a json kategóriája változatlan)
            "const_use".to_owned()
        } else if c.kind == "class_ref" && c.category == "external_call" && !c.target.contains("::")
        {
            // az `X::class` osztály-hivatkozás, nem hívás: külön sor, `(ref)` jel nélkül
            "class_ref".to_owned()
        } else {
            c.category.clone()
        };
        let mut target = shown_target(row, c, lang);
        if c.is_reference() && column != "class_ref" {
            target.push_str(snippet::REF_MARK);
        }
        grouped
            .entry((column, package_label(row, c)))
            .or_default()
            .push(target);
    }
    let mut ordered: Vec<(CategoryKey, Vec<String>)> = grouped.into_iter().collect();
    // a `dynamic_call` a lista végére (a rendezés stabil: a többi marad ábécében)
    ordered.sort_by_key(|((category, _), _)| crate::model::category_rank(category));
    let listed = ordered
        .into_iter()
        .map(|((category, label), targets)| {
            // az azonos cél egyszer; dokumentum-linknél a darabszámmal (`docs/install.md ×3`)
            let mut unique: Vec<(String, usize)> = Vec::new();
            for target in targets {
                match unique.iter_mut().find(|(seen, _)| *seen == target) {
                    Some((_, count)) => *count += 1,
                    None => unique.push((target, 1)),
                }
            }
            unique.sort();
            let counted = matches!(
                category.as_str(),
                "anchor" | "external_url" | "internal_file" | "image"
            );
            let items: Vec<String> = unique
                .iter()
                .map(|(target, count)| {
                    if counted && *count > 1 {
                        format!("{target} ×{count}")
                    } else {
                        target.clone()
                    }
                })
                .collect();
            // az ismétlődő import-modul egyszer: `@/components/ui/dialog::{Dialog, DialogContent}`
            let items = group_modules(items);
            let list = if category == "component_use" {
                factor_paths(&items)
            } else {
                items.join(", ")
            };
            let list = match label {
                Some(label) => format!("{label}: {list}"),
                None => list,
            };
            (category, list)
        })
        .collect();
    (listed, hidden.into_iter().map(str::to_owned).collect())
}

/// Az import-modulból jövő célok (`modul::Név`, ahol a modul JS / TS import-specifikáció: `@/…`, `@scope/pkg`,
/// `./…`, `../…`) modulonként összevonva, ha egy modulból legalább kettő van: `@/components/ui/dialog::Dialog,
/// @/components/ui/dialog::DialogContent` → `@/components/ui/dialog::{Dialog, DialogContent}`. A csoport az első
/// tagja helyén áll; a jelölést hordozó elem (`(ref)`, `×3`, `→ …`: szóköz, vessző, kapcsos zárójel) és minden más
/// cél változatlan.
fn group_modules(items: Vec<String>) -> Vec<String> {
    // az elem `modul::név` bontása: (a `::` helye, a név kezdete); `None`: nem csoportosítható elem
    let split = |item: &str| -> Option<(usize, usize)> {
        if item.contains([' ', ',', '{', '}'])
            || !(item.starts_with('@') || item.starts_with("./") || item.starts_with("../"))
        {
            return None;
        }
        let at = item.find("::")?;
        (at > 0 && at + 2 < item.len()).then_some((at, at + 2))
    };
    let module_of = |item: &str| split(item).map(|(at, _)| item[..at].to_owned());
    let mut counts: Vec<(String, usize)> = Vec::new();
    for item in &items {
        if let Some(module) = module_of(item) {
            match counts.iter_mut().find(|(seen, _)| *seen == module) {
                Some((_, count)) => *count += 1,
                None => counts.push((module, 1)),
            }
        }
    }
    if counts.iter().all(|(_, count)| *count < 2) {
        return items;
    }
    let mut out: Vec<String> = Vec::with_capacity(items.len());
    let mut done: Vec<String> = Vec::new();
    for item in &items {
        let module = module_of(item).filter(|module| {
            counts
                .iter()
                .any(|(seen, count)| seen == module && *count >= 2)
        });
        let Some(module) = module else {
            out.push(item.clone());
            continue;
        };
        if done.contains(&module) {
            continue;
        }
        let names: Vec<&str> = items
            .iter()
            .filter_map(|other| {
                let (at, name) = split(other)?;
                (other[..at] == module).then(|| &other[name..])
            })
            .collect();
        out.push(format!("{module}::{{{}}}", names.join(", ")));
        done.push(module);
    }
    out
}

/// A komponens-utak közös mappa-előtagja kiemelve: `ui/src/components/{atoms/A, organisms/B}.vue`, ha minden
/// elem `<mappa>/Név/Név.vue` alakú (a kapcsos zárójel utáni `.vue` azt jelenti: minden `X` az `X/X.vue`); egyéb
/// esetben `ui/src/components/{atoms/A/A.vue, b.vue}` (teljes fájlnevek). Három elem alatt, vagy ha nincs közös
/// mappa, a lista változatlan.
fn factor_paths(items: &[String]) -> String {
    let plain = || items.join(", ");
    if items.len() < 3
        || items
            .iter()
            .any(|item| item.contains([' ', '{', '}', ',', '\\']))
    {
        return plain();
    }
    let parts: Vec<Vec<&str>> = items.iter().map(|item| item.split('/').collect()).collect();
    let shortest = parts.iter().map(|p| p.len() - 1).min().unwrap_or(0);
    let common = (0..shortest)
        .take_while(|&i| parts.iter().all(|p| p[i] == parts[0][i]))
        .count();
    if common == 0 {
        return plain();
    }
    let prefix = parts[0][..common].join("/");
    // minden elem `…/Név/Név.ext` és azonos kiterjesztésű?
    let doubled = |p: &Vec<&str>| -> Option<(String, String)> {
        let (stem, ext) = p[p.len() - 1].rsplit_once('.')?;
        let dir_at = p.len().checked_sub(2).filter(|at| *at >= common)?;
        (p[dir_at] == stem).then(|| (p[common..p.len() - 1].join("/"), ext.to_owned()))
    };
    let collapsed: Option<Vec<(String, String)>> = parts.iter().map(doubled).collect();
    if let Some(collapsed) = collapsed
        && collapsed.iter().all(|(_, ext)| *ext == collapsed[0].1)
    {
        let names: Vec<&str> = collapsed.iter().map(|(name, _)| name.as_str()).collect();
        return format!("{prefix}/{{{}}}.{}", names.join(", "), collapsed[0].1);
    }
    let rest: Vec<String> = parts.iter().map(|p| p[common..].join("/")).collect();
    format!("{prefix}/{{{}}}", rest.join(", "))
}

/// Go: a feloldott `csomag\Típus::metódus` cél rövid alakja a kimenetben — a csomag-előtag nélkül (`Command::Flags`),
/// és a hívó saját típusának metódusa (`internal_helper`) csak a metódus neve (`Flags`), mint a PHP `$this->x`-nél.
/// A kulcs (a hívó-keresés) a gráfban a teljes marad.
fn short_go_target(row: &QueryResult, call: &Call) -> Option<String> {
    if !row.graph.file.ends_with(".go") {
        return None;
    }
    let resolved = call.resolved.as_deref()?;
    let rest = match row.graph.namespace.as_deref() {
        Some(ns) if !ns.is_empty() => resolved.strip_prefix(&format!("{ns}\\"))?,
        _ => resolved,
    };
    let (owner, method) = rest.split_once("::")?;
    if call.category == "internal_helper" && call.container.as_deref() == Some(owner) {
        return Some(method.to_owned());
    }
    Some(rest.to_owned())
}

/// PHP: a névteres cél (`App\Models\Order::save`, `App\Events\OrderPlaced`) rövid alakja (`Order::save`,
/// `OrderPlaced`), ha a rövid osztálynév ebben a fájlban egyértelműen ugyanezt az osztályt jelenti: a fájl importálja
/// (`use App\Models\Order;`), vagy az osztály a fájl saját névterében áll és a nevét más import nem foglalja le.
/// Minden más esetben (nincs import, álnév, más osztály viseli a rövid nevet) `None`: a teljes név marad. A gráf
/// kulcsa (a hívó-keresés) a teljes név marad.
pub(crate) fn short_php_target<'t>(g: &FileGraph, target: &'t str) -> Option<&'t str> {
    if !crate::lang::filetype::is_php_path(&g.file) {
        return None;
    }
    let class = target.split_once("::").map_or(target, |(class, _)| class);
    let (namespace, short) = class.trim_start_matches('\\').rsplit_once('\\')?;
    if short.is_empty() || namespace.is_empty() {
        return None;
    }
    let full = class.trim_start_matches('\\');
    let known = match g.imports.get(short) {
        Some(imported) => imported.trim_start_matches('\\') == full,
        None => g.namespace.as_deref() == Some(namespace),
    };
    known.then(|| &target[class.len() - short.len()..])
}

/// A hívás kiírt célja: a feloldott (különben a nyers) cél; PHP-ben az importált / saját névterű osztály rövid
/// néven (`short_php_target`); Inertia render-hívásnál utána a page-fájl rövid alakja
/// (`Inertia::render → Pages/Board.vue`, nem létező fájlnál `(missing)`); Ziggy `route('név')` hívásnál a
/// route linkje (`route::register → POST /register · RegisteredUserController@store`). Kötések nélkül a régi.
pub(super) fn shown_target(row: &QueryResult, call: &Call, lang: Lang) -> String {
    let target = short_go_target(row, call).unwrap_or_else(|| {
        let full = call.resolved.as_deref().unwrap_or(&call.target);
        short_php_target(&row.graph, full)
            .unwrap_or(full)
            .to_owned()
    });
    let target = target.as_str();
    // Ziggy `route('név')` hívásnál a Laravel route-tábla linkje (` → POST /uri · X@m`, vagy ` ⚠ no route`)
    if let Some(link) = row.route_link(call, lang) {
        return format!("{target}{link}");
    }
    // `$t('a.b')`: a kulcs hiánya a nyelvfájlokból (` ⚠ missing in hu.json` / ` ⚠ no key`)
    if let Some(link) = row.i18n_link(call, lang) {
        return format!("{target}{link}");
    }
    // dokumentum-link: a nem létező fájl / saját címsor ` ⚠ missing`
    if link_missing(&row.graph, call) {
        return format!("{target}{}", lang.pick(" ⚠ missing", " ⚠ hiányzik"));
    }
    match row.inertia_page(call) {
        Some(page) if page.exists => format!("{target} → {}", page.short),
        Some(page) => format!(
            "{target} → {}{}",
            page.short,
            lang.pick(" (missing)", " (hiányzik)")
        ),
        None => target.to_owned(),
    }
}

/// A `package.json` / `composer.json` fájl függőségeinek zárolt verziója (név → verzió) a csomagtérképből; más
/// fájlnál, vagy csomagtérkép nélkül `None`.
fn manifest_locks(row: &QueryResult) -> Option<std::collections::HashMap<String, String>> {
    let ecosystem = match std::path::Path::new(&row.graph.file)
        .file_name()
        .and_then(|name| name.to_str())?
    {
        "package.json" => "node",
        "composer.json" => "php",
        _ => return None,
    };
    let packages = row.packages.as_ref()?;
    let locks: std::collections::HashMap<String, String> = packages
        .all_direct()
        .into_iter()
        .filter(|package| package.ecosystem.label() == ecosystem)
        .filter_map(|package| Some((package.name.clone(), package.installed.clone()?)))
        .collect();
    (!locks.is_empty()).then_some(locks)
}

/// A függőség-kulcs (`dependencies.vue`, `require.laravel/framework`) zárolt verziója.
pub(super) fn locked_version<'l>(
    locks: &'l std::collections::HashMap<String, String>,
    key: &crate::model::Constant,
) -> Option<&'l str> {
    if key.kind != "key" {
        return None;
    }
    let (section, name) = key.name.split_once('.')?;
    matches!(
        section,
        "dependencies" | "devDependencies" | "peerDependencies" | "require" | "require-dev"
    )
    .then(|| locks.get(name).map(String::as_str))
    .flatten()
}

/// Hiányzik-e a dokumentum-link célja: a relatív fájl nem létezik, vagy a Markdown `#horgony` nem egyezik a fájl
/// egyik címsorának slug-jával sem. Az ellenőrizhetetlen cél (abszolút út, séma, sablon, `%`-kódolás, HTML-id)
/// nem hiányzik.
fn link_missing(g: &FileGraph, call: &Call) -> bool {
    let path = std::path::Path::new(&g.file);
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    let target = call.target.as_str();
    if target.contains(['%', '{', '<', '$']) {
        return false;
    }
    match call.category.as_str() {
        "internal_file" if matches!(extension, "md" | "html" | "htm") => {
            let file = target.split(['#', '?']).next().unwrap_or_default();
            if file.is_empty() || file.starts_with('/') || file.contains(':') {
                return false;
            }
            path.parent().is_some_and(|dir| !dir.join(file).exists())
        }
        "anchor" if extension == "md" => {
            let wanted = target.trim_start_matches('#').to_lowercase();
            !wanted.is_empty() && !heading_slugs(g).contains(&wanted)
        }
        _ => false,
    }
}

/// A fájl címsorainak GitHub-stílusú horgony-neve (kisbetű, szóköz → `-`, írásjel nélkül; az ismétlődőé `-1`, `-2`…).
fn heading_slugs(g: &FileGraph) -> Vec<String> {
    let mut slugs: Vec<String> = Vec::new();
    for m in g.methods.iter().filter(|m| heading_level(m).is_some()) {
        let base: String = m
            .name
            .trim()
            .to_lowercase()
            .chars()
            .filter_map(|c| match c {
                c if c.is_alphanumeric() || c == '_' || c == '-' => Some(c),
                c if c.is_whitespace() => Some('-'),
                _ => None,
            })
            .collect();
        let same = slugs
            .iter()
            .filter(|s| **s == base || is_numbered(s, &base))
            .count();
        slugs.push(if same == 0 {
            base
        } else {
            format!("{base}-{same}")
        });
    }
    slugs
}

/// A `slug` a `base-<szám>` alak (az ismétlődő címsor sorszámozott horgonya).
fn is_numbered(slug: &str, base: &str) -> bool {
    slug.strip_prefix(base)
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// A hívás csomag-címkéje az outline-ban (`guzzle`): csak a csomaghoz rendelt `external_call` / `framework_use`
/// hívásnál, és a `framework_use`-nál nem, ha a csomag maga a framework (`laravel/framework`: a kategória már
/// mondja). Csomagtérkép nélkül mindig `None` (a kimenet a régi).
pub(super) fn package_label(row: &QueryResult, call: &Call) -> Option<String> {
    if !matches!(call.category.as_str(), "external_call" | "framework_use") {
        return None;
    }
    let package = row.package_of(call)?;
    if call.category == "framework_use" && crate::packages::is_framework(&package.name) {
        return None;
    }
    Some(package.label().to_owned())
}
