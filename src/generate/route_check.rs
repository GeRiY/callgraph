//! A kliens HTTP-hívásainak ellenőrzése a projekt route-táblájával: a `gen` és a `modify` után figyelmeztet, ha az
//! új / megváltozott JS / TS / Vue kódban egy saját-API útra (`/…`) menő hívás (`fetch`, `axios.get`, …) olyan
//! URL-t vagy metódust használ, amit egyetlen route sem szolgál ki (elgépelés: `/api/contact` a `/api/contacts` helyett;
//! `axios.put`, ahol csak `patch` van). A tábla a `routes/*.php` fájlokból épül (ugyanaz az értelmező, mint a
//! preseté, az `/api` előtaggal a `routes/api.php` elé); route nélküli (nem Laravel) projektben nem szól semmit.

use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use regex::Regex;

use super::fs::{Env, walk_php};
use super::generator::{GenRequest, Output, Target, WARNING_MARK};
use super::project::relative;
use super::target;
use crate::packages::frameworks::laravel::preset as laravel;

/// Legfeljebb ennyi figyelmeztetés sor (a többi `… +N`).
const MAX_LINES: usize = 3;

/// A route-tábla: (ige, URI) párok; az ige lehet `GET|HEAD`, `ANY` is.
pub type Table = Vec<(String, String)>;

/// Egy kliens-hívás: ige, normalizált út (`${x}` → `{x}`), a sor (1-alapú).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Call {
    verb: String,
    uri: String,
    line: usize,
}

/// Mit tudunk a nem talált hívásról.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Hint {
    None,
    /// Hasonló nevű route (szerkesztési távolság alapján).
    Similar(String),
    /// Az út megvan, de más igével (`PATCH`).
    Verbs(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Finding {
    call: Call,
    hint: Hint,
}

static CALL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?:^|[^\w$])(?:fetch|\$fetch|(?:\$?axios|\$http|http|api|client)\.(get|post|put|patch|delete))\(\s*(?:'(/[^']*)'|"(/[^"]*)"|`(/[^`]*)`)"#,
    )
    .expect("valid regex")
});
static METHOD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"method\s*:\s*['"`](\w+)['"`]"#).expect("valid regex"));
static INTERP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\{\s*([^}]*?)\s*\}").expect("valid regex"));
static API_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"apiPrefix\s*:\s*['"]/?([^'"]+?)/?['"]"#).expect("valid regex"));

/// JS / TS / Vue fájl-e (ezekben keresünk kliens-hívást).
fn is_script(rel: &str) -> bool {
    [".js", ".jsx", ".ts", ".tsx", ".vue", ".mjs", ".cjs"]
        .iter()
        .any(|ext| rel.ends_with(ext))
}

/// Az URL: `${x}` → `{x}`, a lekérdezés / töredék (`?…` / `#…`, kapcsokon kívül) nélkül, záró `/` nélkül.
fn clean(raw: &str) -> String {
    let text = INTERP.replace_all(raw, "{${1}}");
    let mut depth = 0usize;
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            '?' | '#' if depth == 0 => break,
            _ => {}
        }
        out.push(ch);
    }
    let trimmed = out.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Az út szakaszai (üres szakasz nélkül).
fn segs(uri: &str) -> Vec<String> {
    uri.split('/')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Az ige a `method:` beállításból (a hívás utáni néhány sorban), különben `GET`.
fn method_near(lines: &[&str], at: usize, after: usize) -> String {
    let mut tail = lines[at][after..].to_owned();
    for line in lines.iter().skip(at + 1).take(3) {
        tail.push('\n');
        tail.push_str(line);
    }
    // a következő hívás beállítása már nem erre a hívásra vonatkozik
    if let Some(next) = tail.find("fetch(") {
        tail.truncate(next);
    }
    METHOD
        .captures(&tail)
        .map_or_else(|| "GET".to_owned(), |c| c[1].to_uppercase())
}

/// A szöveg kliens-hívásai; `only`: csak ezekben a (1-alapú) sorokban.
fn find_calls(text: &str, only: Option<&BTreeSet<usize>>) -> Vec<Call> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if only.is_some_and(|set| !set.contains(&(i + 1))) {
            continue;
        }
        for caps in CALL.captures_iter(line) {
            let Some(raw) = caps.get(2).or(caps.get(3)).or(caps.get(4)) else {
                continue;
            };
            // `//cdn.example/x`: protokoll-relatív, másik gép
            if raw.as_str().starts_with("//") {
                continue;
            }
            let verb = match caps.get(1) {
                Some(v) => v.as_str().to_uppercase(),
                None => method_near(&lines, i, caps.get(0).map_or(0, |m| m.end())),
            };
            out.push(Call {
                verb,
                uri: clean(raw.as_str()),
                line: i + 1,
            });
        }
    }
    out
}

/// A kliens-szakaszok illeszkednek-e a route-szakaszokhoz (`{param}` / `${x}` bármelyik szakaszt elfogadja; a záró
/// `{x?}` elhagyható).
fn fits(client: &[String], route: &[String]) -> bool {
    let same = |c: &[String], r: &[String]| {
        c.len() == r.len()
            && c.iter()
                .zip(r)
                .all(|(c, r)| r.starts_with('{') || c.contains('{') || c == r)
    };
    same(client, route)
        || route
            .last()
            .is_some_and(|last| last.starts_with('{') && last.ends_with("?}"))
            && same(client, &route[..route.len() - 1])
}

/// A route kiszolgálja-e az igét.
fn verb_ok(route_verb: &str, verb: &str) -> bool {
    route_verb == "ANY" || route_verb.split('|').any(|v| v.eq_ignore_ascii_case(verb))
}

/// Az út összehasonlításra: a paraméterek `{}`-ra egyszerűsítve.
fn canon(segs: &[String]) -> String {
    segs.iter()
        .map(|s| if s.contains('{') { "{}" } else { s.as_str() })
        .collect::<Vec<_>>()
        .join("/")
}

/// Szerkesztési távolság (Levenshtein).
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// A route nélküli hívások a táblához képest.
fn unmatched(calls: Vec<Call>, table: &[(String, String)]) -> Vec<Finding> {
    let routes: Vec<(&str, &str, Vec<String>)> = table
        .iter()
        .map(|(v, u)| (v.as_str(), u.as_str(), segs(u)))
        .collect();
    calls
        .into_iter()
        .filter_map(|call| {
            let client = segs(&call.uri);
            let same_path: Vec<_> = routes.iter().filter(|r| fits(&client, &r.2)).collect();
            if same_path.iter().any(|r| verb_ok(r.0, &call.verb)) {
                return None;
            }
            let hint = if same_path.is_empty() {
                let mine = canon(&client);
                routes
                    .iter()
                    .map(|r| {
                        (
                            distance(&mine, &canon(&r.2)),
                            !verb_ok(r.0, &call.verb),
                            r.1,
                        )
                    })
                    .filter(|(d, ..)| *d <= 3 && *d * 3 <= mine.len())
                    .min()
                    .map_or(Hint::None, |(_, _, uri)| Hint::Similar(uri.to_owned()))
            } else {
                let verbs: BTreeSet<String> = same_path
                    .iter()
                    .flat_map(|r| r.0.split('|'))
                    .map(str::to_uppercase)
                    .filter(|v| v != "HEAD")
                    .collect();
                Hint::Verbs(verbs.into_iter().collect::<Vec<_>>().join("|"))
            };
            Some(Finding { call, hint })
        })
        .collect()
}

/// A figyelmeztető sorok: legfeljebb `MAX_LINES`, a többi `… +N`.
fn render(findings: &[Finding]) -> Vec<String> {
    let mut out: Vec<String> = findings
        .iter()
        .take(MAX_LINES)
        .map(|f| {
            let (verb, uri, line) = (&f.call.verb, &f.call.uri, f.call.line);
            let text = match &f.hint {
                Hint::None => crate::tf!(
                    "no route for {} {} (L{})",
                    "nincs route ehhez: {} {} (L{})",
                    verb,
                    uri,
                    line
                ),
                Hint::Similar(near) => crate::tf!(
                    "no route for {} {} (L{}) — did you mean {}?",
                    "nincs route ehhez: {} {} (L{}) — erre gondoltál: {}?",
                    verb,
                    uri,
                    line,
                    near
                ),
                Hint::Verbs(verbs) => crate::tf!(
                    "no route for {} {} (L{}) — that URL takes {}",
                    "nincs route ehhez: {} {} (L{}) — ez az URL ezt fogadja: {}",
                    verb,
                    uri,
                    line,
                    verbs
                ),
            };
            format!("{WARNING_MARK}{text}")
        })
        .collect();
    if findings.len() > MAX_LINES {
        out.push(format!("… +{}", findings.len() - MAX_LINES));
    }
    out
}

/// A `bootstrap/app.php` `apiPrefix:` értéke (alapból `api`).
fn api_prefix(env: Env<'_>) -> String {
    env.fs
        .read(&env.root.join("bootstrap/app.php"))
        .ok()
        .and_then(|text| API_PREFIX.captures(&text).map(|c| c[1].to_owned()))
        .unwrap_or_else(|| "api".to_owned())
}

/// A projekt route-táblája a `routes/*.php` fájlokból; a `routes/api.php` route-jai elé a Laravel `/api`-t teszi.
pub fn route_table(env: Env<'_>) -> Table {
    let prefix = api_prefix(env);
    let mut table = Vec::new();
    for path in walk_php(env.fs, env.root.join("routes")) {
        let Ok(text) = env.fs.read(&path) else {
            continue;
        };
        let rel = relative(env.root, &path).unwrap_or_default();
        for route in laravel::routes_of(&rel, &text) {
            let uri = if rel == "routes/api.php" {
                format!("/{prefix}/{}", route.uri.trim_start_matches('/'))
            } else {
                route.uri
            };
            table.push((route.verb, uri));
        }
    }
    table
}

/// A tiszta mag: a szöveg figyelmeztető sorai a megadott táblával.
pub fn check(
    text: &str,
    only: Option<&BTreeSet<usize>>,
    table: &[(String, String)],
) -> Vec<String> {
    if table.is_empty() {
        return Vec::new();
    }
    render(&unmatched(find_calls(text, only), table))
}

/// A fájl (új) szövegének figyelmeztetései: csak JS / TS / Vue fájlra, és csak ha a projektnek vannak PHP route-jai.
/// `only`: a megváltozott (1-alapú) sorok.
pub fn for_file(
    env: Env<'_>,
    rel: &str,
    text: &str,
    only: Option<&BTreeSet<usize>>,
) -> Vec<String> {
    if !is_script(rel) || find_calls(text, only).is_empty() {
        return Vec::new();
    }
    check(text, only, &route_table(env))
}

/// Azok az (1-alapú) sorok az új szövegben, amelyek a régiben nem voltak meg (soronként, többszörösen számolva).
pub fn changed_lines(old: &str, new: &str) -> BTreeSet<usize> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for line in old.lines() {
        *seen.entry(line).or_default() += 1;
    }
    new.lines()
        .enumerate()
        .filter(|(_, line)| match seen.get_mut(line) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        })
        .map(|(i, _)| i + 1)
        .collect()
}

/// A `gen` célfájlja és a régi szövege (a futás előtt), a változott sorok megállapításához.
pub fn target_before(env: Env<'_>, request: &GenRequest) -> Option<(String, String)> {
    let file = match &request.target {
        Target::Write { file } | Target::Into { file, .. } | Target::Replace { file, .. } => file,
        Target::Preview => return None,
    };
    let rel = target::rel(env.root, file).ok()?;
    let old = env.fs.read(&env.root.join(&rel)).unwrap_or_default();
    Some((rel, old))
}

/// A `gen` figyelmeztetései: előnézetnél a generált kód, íráskor a fájl új sorai.
pub fn for_gen(
    env: Env<'_>,
    request: &GenRequest,
    before: Option<&(String, String)>,
    output: &Output,
) -> Vec<String> {
    if request.mode.dry() {
        let text = output.lines.join("\n");
        return match before {
            Some((rel, _)) => for_file(env, rel, &text, None),
            None => for_file(env, "preview.js", &text, None),
        };
    }
    let Some((rel, old)) = before else {
        return Vec::new();
    };
    let Ok(new) = env.fs.read(&env.root.join(rel)) else {
        return Vec::new();
    };
    for_file(env, rel, &new, Some(&changed_lines(old, &new)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        [
            ("GET|HEAD", "/api/contacts"),
            ("POST", "/api/contacts"),
            ("GET|HEAD", "/api/contacts/{contact}"),
            ("PATCH", "/api/contacts/{contact}"),
            ("GET|HEAD", "/dashboard"),
        ]
        .iter()
        .map(|(v, u)| ((*v).to_owned(), (*u).to_owned()))
        .collect()
    }

    fn run(text: &str) -> Vec<String> {
        check(text, None, &table())
    }

    #[test]
    fn matching_calls_are_silent() {
        let text = "fetch('/api/contacts');\naxios.post('/api/contacts', body);\naxios.patch(`/api/contacts/${id}`, body);\nfetch('/dashboard', { method: 'GET' });";
        assert!(run(text).is_empty(), "{:?}", run(text));
    }

    #[test]
    fn a_typo_gets_a_suggestion() {
        let out = run("const a = 1;\nfetch('/api/contact');");
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].starts_with(WARNING_MARK), "{out:?}");
        assert!(out[0].contains("GET /api/contact (L2)"), "{out:?}");
        assert!(out[0].contains("/api/contacts?"), "{out:?}");
    }

    #[test]
    fn a_wrong_method_names_the_right_one() {
        let out = run("axios.put(`/api/contacts/${id}`, body);");
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].contains("PUT /api/contacts/{id}"), "{out:?}");
        assert!(out[0].contains("PATCH"), "{out:?}");
    }

    #[test]
    fn the_fetch_method_comes_from_its_options() {
        let out = run("fetch('/api/contacts', {\n  method: 'DELETE',\n});");
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].contains("DELETE /api/contacts"), "{out:?}");
    }

    #[test]
    fn a_template_literal_param_fits_a_route_param() {
        assert!(run("axios.get(`/api/contacts/${contact.id}?full=1`);").is_empty());
        assert!(run("axios.get(`/api/contacts/${a ? b : c}`);").is_empty());
    }

    #[test]
    fn external_urls_are_ignored() {
        let text =
            "fetch('https://example.com/api/x');\naxios.get('//cdn.example.com/x');\nfetch(url);";
        assert!(run(text).is_empty(), "{:?}", run(text));
    }

    #[test]
    fn no_routes_means_silence() {
        assert!(check("fetch('/api/contact');", None, &[]).is_empty());
    }

    #[test]
    fn only_the_changed_lines_are_checked() {
        let text = "fetch('/api/old');\nfetch('/api/new');";
        let only: BTreeSet<usize> = [2].into();
        let out = check(text, Some(&only), &table());
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].contains("(L2)"), "{out:?}");
    }

    #[test]
    fn at_most_three_lines_and_a_count() {
        let text = (1..=5)
            .map(|i| format!("fetch('/nope/{i}x');"))
            .collect::<Vec<_>>()
            .join("\n");
        let out = run(&text);
        assert_eq!(out.len(), 4, "{out:?}");
        assert_eq!(out[3], "… +2");
    }

    #[test]
    fn changed_lines_are_the_new_ones() {
        let set = changed_lines("a\nb\nc\n", "a\nx\nb\nc\nb\n");
        assert_eq!(set.into_iter().collect::<Vec<_>>(), vec![2, 5]);
    }

    #[test]
    fn distance_counts_edits() {
        assert_eq!(distance("contact", "contacts"), 1);
        assert_eq!(distance("", "ab"), 2);
        assert_eq!(distance("kitten", "sitting"), 3);
    }
}
