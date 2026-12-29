//! Definícióhoz horgonyzott hívó-keresés (`callgraph callers <fájl>::<metódus>`): a definíció ismert (fajta,
//! konténer, nyelv, fájl), ezért a biztos hívók (a típusra / modulra feloldott hívások és az ő hívóik) és a csak név
//! szerint illeszkedők (`?`, a fogadó típusa ismeretlen) külön listát kapnak — az utóbbiból a hívás alakja kiszűri
//! azt, ami ezt a definíciót nem hívhatja (lásd `forms`). A mintára illeszkedő, de más definíciót hívó élek
//! (azonos nevű modul egy másik fájlban, más névtér azonos nevű osztálya, generált vagy más nyelvű fájl) kimaradnak.

use std::collections::HashSet;

use super::forms::same_family;
use super::hierarchy::{normalize, same_type, split_target};
use super::probable;
use super::query::{CallerIndex, CallerRow, Edge, Uncertain, Verdict, symbol_key};
use crate::error::Result;
use crate::model::{FileGraph, Method};
use crate::packages::frameworks::laravel::wayfinder;

/// Egy definíció hívói: a biztosak szintenként (`level`), és a bizonytalanok (mind 1. szintű, `guessed`).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct DefinitionCallers {
    pub certain: Vec<CallerRow>,
    /// Név szerint illeszkedő, de valószínű (`≈`) hívók (PHP: a fogadó az osztály nevét viseli, vagy a metódusnevet
    /// egyetlen osztálycsalád deklarálja); mind 1. szintű, `guessed`. Nincs átfedés az `uncertain` listával.
    pub probable: Vec<CallerRow>,
    pub uncertain: Vec<CallerRow>,
}

/// A fájlon belül egyedivé tett név (`save@L5`: a második `save` definíció; Swift extension: `Típus@L12`) a
/// `@L<sor>` jelölés nélkül — a hívások célja a puszta név.
pub(crate) fn plain_name(name: &str) -> &str {
    match name.rsplit_once("@L") {
        Some((base, line))
            if !base.is_empty()
                && !line.is_empty()
                && line.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            base
        }
        _ => name,
    }
}

/// A konténer fajtája (`class`, `module`, `mod`, `component`…) a fájl gráfjából.
fn container_kind<'a>(graph: &'a FileGraph, container: &str) -> Option<&'a str> {
    graph
        .containers
        .iter()
        .find(|candidate| candidate.name == container)
        .map(|candidate| candidate.kind.as_str())
}

/// A definíció hívó-keresési mintája: `Konténer::név` (a `?::név` név szerint illeszkedik rá); konténer nélkül a
/// név bárhol; konstruktornál maga a típus is (`new X`, `X(…)`); JS / TS / Vue fájlnál a modul-kulcsos cél is
/// (`util.ts::név`, `util.ts::Osztály.név`) — osztály metódusánál a `util.ts::név` nem (az a modul függvénye).
/// A név és a konténer az egyedivé tevő `@L<sor>` jelölés nélkül áll a mintában.
pub(crate) fn definition_pattern(graph: &FileGraph, method: &Method) -> String {
    let name = regex::escape(plain_name(&method.name));
    let Some(raw_container) = method.container.as_deref() else {
        return format!(r"(^|::|\.|->|\\){name}$");
    };
    let container = regex::escape(plain_name(raw_container));
    if matches!(method.name.as_str(), "__construct" | "__init__") {
        return format!(r"(^|\W){container}(::{name})?$");
    }
    match graph.module.as_deref() {
        Some(module) => {
            let class = container_kind(graph, raw_container) == Some("class");
            let composable = if class {
                String::new()
            } else {
                composable_forms(
                    graph,
                    method,
                    &container,
                    &regex::escape(&module.replace('\\', "/")),
                )
            };
            let module = regex::escape(&module.replace('\\', "/"));
            if class {
                format!(r"(?-i)(^|\W)({container}::{name}|{module}::{container}\.{name})$")
            } else {
                format!(
                    r"(?-i)(^|\W)({container}::{name}|{module}::{name}|{module}::{container}\.{name}{composable})$"
                )
            }
        }
        None => format!(r"(?-i)(^|\W){container}::{name}$"),
    }
}

/// A composable belső függvényének (`useX.load`) hívási alakjai a `useX().load` hívásokhoz: a modul- és a
/// konténer-kulcsos (feloldatlan alias-os import), a fájlon belüli alak, és a visszaadott alias-nevek
/// (`return { refresh: load }` → `useX().refresh`). Más definíciónál üres; a visszatérés `|`-vel kezdődik.
fn composable_forms(graph: &FileGraph, method: &Method, container: &str, module: &str) -> String {
    let Some((base, member)) = plain_name(&method.name).split_once('.') else {
        return String::new();
    };
    let mut members = vec![member.to_owned()];
    for call in &graph.calls {
        if call.handler == Some(true)
            && call.kind == "func_call"
            && call.caller.as_deref() == Some(base)
            && call.target == member
            && let Some(alias) = call.args.as_deref().and_then(<[String]>::first)
            && !members.contains(alias)
        {
            members.push(alias.clone());
        }
    }
    let base = regex::escape(base);
    let members: Vec<String> = members.iter().map(|m| regex::escape(m)).collect();
    let members = members.join("|");
    format!(
        r"|{module}::{base}\(\)\.({members})|{container}::{base}\(\)\.({members})|{base}\(\)\.({members})"
    )
}

/// Generált (Wayfinder) mappában áll-e a fájl; az út `\`-es is lehet (Windows).
fn generated(path: &str) -> bool {
    wayfinder::generated_dir(&path.replace('\\', "/")).is_some()
}

/// A szöveg a `key` kulccsal (`tests::helper`) végződik-e, szóhatáron (`my_tests::helper` nem az).
fn keyed(text: &str, key: &str) -> bool {
    text.strip_suffix(key).is_some_and(|head| {
        head.chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
    })
}

/// Egy definíció mint horgony: az 1. szintű, a mintára illeszkedő élek szűrője (`judge`).
struct Anchor<'a> {
    index: &'a CallerIndex,
    /// A definíció fájlja (a gráf kulcsa).
    file: &'a str,
    /// Maga a definíció generált mappában áll: ott a generált hívó is hívó.
    generated: bool,
    /// A definíció puszta neve kisbetűvel.
    name: String,
    /// A konténer rövid neve kisbetűvel (konténer nélkül üres).
    container: String,
    /// A definíció típusa és rokonai (normalizált nevek); konténer nélkül üres.
    kin: Vec<String>,
    /// Fájlhoz kötött (modul / komponens) konténernél a definíció kulcsa (`tests::helper`): a név más fájlban is
    /// állhat, ott a saját definícióját jelenti.
    module_key: Option<String>,
    /// PHP: azok a leszármazottak, amelyekben a metódust egy közelebbi törzs adja (a saját trait-jük vagy egy
    /// köztes, felüldefiniáló szülő — osztály > trait > szülő): a rajtuk át érkező hívás nem ezt a törzset futtatja.
    shadowed: Vec<String>,
}

impl<'a> Anchor<'a> {
    fn new(index: &'a CallerIndex, file: &'a str, graph: &FileGraph, method: &Method) -> Self {
        let name = plain_name(&method.name);
        let namespace = graph.namespace.as_deref().unwrap_or("");
        let mut kin: Vec<String> = Vec::new();
        let mut module_key = None;
        let mut short = String::new();
        if let Some(raw) = method.container.as_deref() {
            let container = plain_name(raw);
            short = container.to_ascii_lowercase();
            let owner = normalize(&symbol_key(namespace, None, container));
            kin.extend(
                index
                    .hierarchy()
                    .related(&owner, name)
                    .into_iter()
                    .map(|(key, _)| key),
            );
            kin.insert(0, owner);
            if matches!(
                container_kind(graph, raw),
                Some("module" | "mod" | "component")
            ) {
                module_key = Some(symbol_key(namespace, Some(container), name));
            }
        }
        let mut shadowed = Vec::new();
        if file.to_ascii_lowercase().ends_with(".php")
            && !method.is_abstract
            && let Some(owner) = kin.first()
        {
            let hierarchy = index.hierarchy();
            let above = hierarchy.ancestors(owner);
            for key in &kin[1..] {
                let below = !above.iter().any(|(up, _)| up == key);
                let other = hierarchy
                    .provider(key, name)
                    .is_some_and(|by| !same_type(&by, owner));
                if below && other {
                    shadowed.push(key.clone());
                }
            }
        }
        Self {
            index,
            file,
            generated: generated(file),
            name: name.to_ascii_lowercase(),
            container: short,
            kin,
            module_key,
            shadowed,
        }
    }

    /// A cél egy olyan leszármazotton át hívja-e a metódust, amelyben közelebbi törzs fut (`shadowed`).
    fn shadowed(&self, target: &str) -> bool {
        !self.shadowed.is_empty()
            && split_target(target).is_some_and(|(ty, method)| {
                method == self.name && self.shadowed.iter().any(|key| same_type(&ty, key))
            })
    }

    /// A cél egy azonos rövid nevű, de más névtérbeli (és nem rokon) típus azonos nevű metódusa-e
    /// (`App\Admin\Report::build` az `App\Report::build` definíciónál).
    fn foreign(&self, target: &str) -> bool {
        if self.container.is_empty() {
            return false;
        }
        let Some((ty, method)) = split_target(target) else {
            return false;
        };
        let short = ty.rsplit("::").next().unwrap_or(&ty);
        method == self.name
            && short == self.container
            && ty.contains("::")
            && !self.kin.iter().any(|key| same_type(&ty, key))
    }

    /// A név szerinti (`?`) sorok szétválasztása: (valószínű `≈`, bizonytalan `?`). Csak PHP-definíciónál, osztály
    /// metódusánál. Valószínű a sor, ha a hívás fogadója az osztály nevét viseli (`$order->név()`), vagy a nevet
    /// egyetlen osztálycsalád deklarálja (nem közhelyes név, a családban nincs `__call`).
    fn promote(
        &self,
        index: &CallerIndex,
        name: &str,
        rows: Vec<CallerRow>,
    ) -> (Vec<CallerRow>, Vec<CallerRow>) {
        let Some(owner) = self.kin.first() else {
            return (Vec::new(), rows);
        };
        if !self.file.to_ascii_lowercase().ends_with(".php") || rows.is_empty() {
            return (Vec::new(), rows);
        }
        let unique = !probable::is_common(name) && self.single_family(owner, name);
        let sites: HashSet<(&str, u32)> = rows
            .iter()
            .map(|row| (row.file.as_str(), row.line))
            .collect();
        let named = if unique {
            HashSet::new()
        } else {
            index.sites_naming_class(name, &self.container, &sites)
        };
        let (likely, other): (Vec<CallerRow>, Vec<CallerRow>) = rows
            .into_iter()
            .partition(|row| unique || named.contains(&(row.file.clone(), row.line)));
        (likely, other)
    }

    /// A `name` metódust pontosan egy osztálycsalád (az `owner` típusa, őse és leszármazottja) deklarálja, és a
    /// családban nincs `__call`. (A `@method` / `@mixin` docblock nem ismert: nem vizsgáljuk.)
    fn single_family(&self, owner: &str, name: &str) -> bool {
        let shapes = self.index.shapes();
        let family = self.index.hierarchy().family(owner);
        let inside = |key: &str| {
            split_target(key)
                .is_some_and(|(ty, _)| family.iter().any(|member| same_type(&ty, member)))
        };
        shapes.declarers(name).into_iter().all(inside)
            && !shapes.declarers("__call").into_iter().any(inside)
    }

    /// Egy 1. szintű, a mintára illeszkedő él sorsa.
    fn judge(&self, edge: &Edge) -> Verdict {
        let caller_file = edge.row.file.as_str();
        // generált fájl (Wayfinder `resources/js/actions/…`): a PHP-akció tükre, nem hívója
        if !self.generated && generated(caller_file) {
            return Verdict::Skip;
        }
        // az index által kötött él (route → akció, Wayfinder-hívás → akció, event → figyelő) nyelvek között is hívó
        if edge.rewritten {
            return Verdict::Certain;
        }
        // más nyelvcsalád azonos nevű típusa / modulja: nem ez a definíció
        if !same_family(caller_file, self.file) {
            return Verdict::Skip;
        }
        if self.foreign(&edge.row.target) || self.foreign(&edge.lookup) {
            return Verdict::Skip;
        }
        if self.shadowed(&edge.row.target) || self.shadowed(&edge.lookup) {
            return Verdict::Skip;
        }
        // futásidőben választott bekötésű interfész (closure): a hívás ezt az osztályt csak egy futásnál éri el (`?`),
        // akkor is, ha a rövid név azonos (`Contracts\Cache` ↔ `Cache`)
        if let Some(owner) = self.kin.first() {
            for target in [&edge.row.target, &edge.lookup] {
                if let Some((ty, _)) = split_target(target)
                    && !same_type(&ty, owner)
                    && self.kin.iter().any(|key| same_type(&ty, key))
                    && let Some(verdict) = self.index.runtime_verdict(&ty, owner)
                {
                    return verdict;
                }
            }
        }
        // a modul-kulcsos cél (`lib/util.ts::név`) pontos: csak a `Konténer::név` alakú egyezés kétes
        if let Some(key) = &self.module_key
            && caller_file != self.file
            && (keyed(&edge.row.target, key) || keyed(&edge.lookup, key))
        {
            let (files, own) = self.index.shapes().definers(key, &self.name, caller_file);
            // a hívó fájlja maga is definiál ilyen kulcsút (`tests::helper`): a sajátját hívja
            if own {
                return Verdict::Skip;
            }
            // több fájl definiálja, a hívóé nem: a cél a névből nem dönthető el
            if files > 1 {
                return Verdict::Uncertain;
            }
        }
        Verdict::Certain
    }
}

/// A hívási helyek kulcsa az összevonáshoz: (fájl, sor, konténer, hívó, cél).
type SiteKey = (String, u32, Option<String>, String, String);

impl CallerIndex {
    /// PHP trait / szülő-osztály metódusa: az öröklő (felül nem definiáló) osztályok interfészén / törzset nem adó
    /// ősén át érkező hívások is hívók (`$this->manager->driver()->describe()` egy `PaymentGateway` fogadón a
    /// trait `describe` törzsét futtathatja) — `via <Interfész>` jelöléssel, és a hívóik a további szinteken.
    /// Visszaad: (biztos sorok szintenként, a szűrő által el nem döntött 1. szintű sorok). Más nyelvnél,
    /// konstruktornál, absztrakt metódusnál és konténer nélkül üres.
    fn contract_callers(
        &self,
        anchor: &Anchor<'_>,
        method: &Method,
        depth: usize,
    ) -> Result<(Vec<CallerRow>, Vec<CallerRow>)> {
        let name = plain_name(&method.name);
        let Some(owner) = anchor.kin.first() else {
            return Ok((Vec::new(), Vec::new()));
        };
        if !anchor.file.to_ascii_lowercase().ends_with(".php")
            || method.is_abstract
            || name == "__construct"
        {
            return Ok((Vec::new(), Vec::new()));
        }
        let contracts = self.hierarchy().contracts_of_users(owner, name);
        if contracts.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let mut labels: Vec<String> = contracts
            .iter()
            .map(|(_, label)| regex::escape(label))
            .collect();
        labels.sort();
        labels.dedup();
        let pattern = format!(r"(^|\W)({})::{}$", labels.join("|"), regex::escape(name));
        // a rövid név más névtér azonos nevű típusára is illene: a cél típusa pontosan egy jelölt (vagy rokon)
        let contract_of = |target: &str| -> Option<usize> {
            let (ty, called) = split_target(target)?;
            if called != anchor.name {
                return None;
            }
            contracts.iter().position(|(key, _)| same_type(&ty, key))
        };
        let kin_target = |target: &str| {
            split_target(target).is_some_and(|(ty, called)| {
                called == anchor.name && anchor.kin.iter().any(|key| same_type(&ty, key))
            })
        };
        let judge: &dyn Fn(&Edge) -> Verdict = &|edge| {
            let fits = |target: &str| contract_of(target).is_some() || kin_target(target);
            if fits(&edge.row.target) || fits(&edge.lookup) {
                anchor.judge(edge)
            } else {
                Verdict::Skip
            }
        };
        let (mut rows, demoted) =
            self.callers_judged(&pattern, depth, false, Uncertain::Drop, Some(judge))?;
        for row in rows.iter_mut().filter(|row| row.level == 1) {
            if row.via.is_none() {
                row.via = contract_of(&row.target).map(|at| contracts[at].1.clone());
            }
        }
        Ok((rows, demoted))
    }

    /// A `file` fájl `method` definíciójának hívói `depth` szintig. A biztos hívók a meglévő szint-bejárásból
    /// jönnek (a név szerinti egyezések nélkül), a definícióhoz szűrve (`Anchor::judge`); a bizonytalanok a
    /// definíció nyelvcsaládjának név szerinti egyezései és a szűrő által el nem döntött élek, a biztosak és a
    /// definíció saját (rekurzív) hívása nélkül.
    pub(crate) fn definition_callers(
        &self,
        file: &str,
        graph: &FileGraph,
        method: &Method,
        depth: usize,
    ) -> Result<DefinitionCallers> {
        let pattern = definition_pattern(graph, method);
        let name = plain_name(&method.name);
        let anchor = Anchor::new(self, file, graph, method);
        let own = |row: &CallerRow| {
            row.file == file && row.caller == method.name && row.container == method.container
        };
        let judge: &dyn Fn(&Edge) -> Verdict = &|edge| anchor.judge(edge);
        let (mut certain, mut demoted) =
            self.callers_judged(&pattern, depth, false, Uncertain::Drop, Some(judge))?;
        let (more, more_demoted) = self.contract_callers(&anchor, method, depth)?;
        if !more.is_empty() {
            certain.extend(more);
            // egy hívási hely egyszer, a legkisebb szintjén (az első lista sorai elöl maradnak)
            certain.sort_by_key(|row| row.level);
            let mut listed: HashSet<SiteKey> = HashSet::new();
            certain.retain(|row| {
                listed.insert((
                    row.file.clone(),
                    row.line,
                    row.container.clone(),
                    row.caller.clone(),
                    row.target.clone(),
                ))
            });
            certain.sort_by(|a, b| (a.level, &a.file, a.line).cmp(&(b.level, &b.file, b.line)));
        }
        demoted.extend(more_demoted);
        certain.retain(|row| !(row.level == 1 && own(row)));
        // PHP: a privát metódust csak a saját osztály hívhatja — kívülről a név szerinti egyezés nem jelölt
        let private = file.to_ascii_lowercase().ends_with(".php")
            && method.visibility.as_deref() == Some("private");
        let uncertain = {
            let seen: HashSet<(&str, u32)> = certain
                .iter()
                .filter(|row| row.level == 1)
                .map(|row| (row.file.as_str(), row.line))
                .collect();
            let mut rows: Vec<CallerRow> = self
                .name_matches_of(&pattern, name, file, &anchor.kin)
                .into_iter()
                .chain(demoted)
                .filter(|row| !own(row) && !seen.contains(&(row.file.as_str(), row.line)))
                .filter(|row| !private || (row.file == file && row.container == method.container))
                .filter(|row| anchor.generated || !generated(&row.file))
                .collect();
            rows.sort_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)));
            rows.dedup_by(|a, b| a.file == b.file && a.line == b.line);
            // a célhoz közelebbi (azonos névtér / mappa) jelöltek elöl; a sorrend egyébként fájl, sor szerinti
            let near = |path: &str| {
                path.split('/')
                    .zip(file.split('/'))
                    .take_while(|(a, b)| a == b)
                    .count()
            };
            rows.sort_by_key(|row| std::cmp::Reverse(near(&row.file)));
            rows
        };
        let (probable, uncertain) = anchor.promote(self, name, uncertain);
        Ok(DefinitionCallers {
            certain,
            probable,
            uncertain,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Call, Container, FileGraphBuilder};

    #[test]
    fn the_line_mark_is_stripped_from_unique_names() {
        assert_eq!(plain_name("save@L5"), "save");
        assert_eq!(plain_name("save"), "save");
        assert_eq!(plain_name("mail@Lists"), "mail@Lists");
        assert_eq!(plain_name("@L5"), "@L5");
        assert_eq!(plain_name("save@L"), "save@L");
    }

    fn container(kind: &str, name: &str) -> Container {
        Container {
            kind: kind.to_owned(),
            name: name.to_owned(),
            line: 1,
            end_line: 99,
            is_abstract: None,
            is_final: None,
            extends: None,
            implements: None,
            traits: None,
            doc: None,
        }
    }

    fn method(container: &str, name: &str, line: u32) -> Method {
        Method {
            container: Some(container.to_owned()),
            name: name.to_owned(),
            line,
            end_line: Some(line),
            visibility: None,
            is_static: false,
            is_abstract: false,
            kind: None,
            params: Vec::new(),
            return_type: None,
            doc_types: None,
            doc: None,
            body: None,
        }
    }

    /// Egy `fn_call` hívás a `container::caller` metódusból, a megadott feloldott céllal.
    fn call(container: &str, caller: &str, target: &str, resolved: &str, line: u32) -> Call {
        Call::new("func_call", target, "internal_helper")
            .at(line)
            .within(Some(container.to_owned()), Some(caller.to_owned()))
            .resolved(Some(resolved.to_owned()))
    }

    /// Rust-fájl: `modul` fájl-modul, benne `mod tests` a `helper` segédfüggvénnyel (ha `defines`) és egy
    /// `tests::check` teszttel, amely a `tests::helper` célt hívja.
    fn rust_file(path: &str, module: &str, defines: bool) -> FileGraph {
        let mut builder = FileGraphBuilder::new(path);
        builder.container(container("module", module));
        builder.container(container("mod", "tests"));
        if defines {
            builder.method(method("tests", "helper", 3));
        }
        builder.method(method("tests", "check", 7));
        builder.call(call("tests", "check", "helper", "tests::helper", 8));
        builder.build()
    }

    fn callers(found: &[CallerRow]) -> Vec<&str> {
        found.iter().map(|row| row.file.as_str()).collect()
    }

    #[test]
    fn a_module_function_keeps_only_the_callers_of_its_own_file() {
        let a = rust_file("/p/src/a.rs", "a", true);
        let b = rust_file("/p/src/b.rs", "b", true);
        // a `c.rs` nem definiál `tests::helper`-t, de két másik fájl igen: a célja nem dönthető el
        let c = rust_file("/p/src/c.rs", "c", false);
        let index = CallerIndex::build([
            ("/p/src/a.rs", &a),
            ("/p/src/b.rs", &b),
            ("/p/src/c.rs", &c),
        ]);
        let helper = a.methods.iter().find(|m| m.name == "helper").unwrap();
        assert_eq!(definition_pattern(&a, helper), r"(?-i)(^|\W)tests::helper$");
        let found = index
            .definition_callers("/p/src/a.rs", &a, helper, 1)
            .unwrap();
        assert_eq!(callers(&found.certain), ["/p/src/a.rs"]);
        assert_eq!(callers(&found.uncertain), ["/p/src/c.rs"]);
        assert!(found.uncertain[0].guessed);
    }

    #[test]
    fn a_unique_module_function_keeps_the_callers_of_other_files() {
        let a = rust_file("/p/src/a.rs", "a", true);
        let c = rust_file("/p/src/c.rs", "c", false);
        let index = CallerIndex::build([("/p/src/a.rs", &a), ("/p/src/c.rs", &c)]);
        let helper = a.methods.iter().find(|m| m.name == "helper").unwrap();
        let found = index
            .definition_callers("/p/src/a.rs", &a, helper, 1)
            .unwrap();
        assert_eq!(callers(&found.certain), ["/p/src/a.rs", "/p/src/c.rs"]);
        assert!(found.uncertain.is_empty());
    }

    /// PHP-fájl egy `Report` osztállyal a megadott névtérben (`build` metódus), és egy `Caller::run` hívóval,
    /// amely a `resolved` célt hívja.
    fn php_file(path: &str, namespace: &str, resolved: &str) -> FileGraph {
        let mut builder = FileGraphBuilder::new(path);
        builder.namespace_if_unset(Some(namespace.to_owned()));
        builder.container(container("class", "Report"));
        builder.container(container("class", "Caller"));
        builder.method(method("Report", "build", 3));
        builder.method(method("Caller", "run", 7));
        builder.call(
            Call::new("static_call", "Report::build", "static_call")
                .at(8)
                .within(Some("Caller".to_owned()), Some("run".to_owned()))
                .resolved(Some(resolved.to_owned())),
        );
        builder.build()
    }

    #[test]
    fn a_same_named_class_of_another_namespace_is_not_a_caller() {
        let app = php_file("/p/app/Report.php", "App", "App\\Report::build");
        let admin = php_file(
            "/p/app/Admin/Report.php",
            "App\\Admin",
            "App\\Admin\\Report::build",
        );
        let index = CallerIndex::build([
            ("/p/app/Report.php", &app),
            ("/p/app/Admin/Report.php", &admin),
        ]);
        let build = app.methods.iter().find(|m| m.name == "build").unwrap();
        let found = index
            .definition_callers("/p/app/Report.php", &app, build, 1)
            .unwrap();
        assert_eq!(callers(&found.certain), ["/p/app/Report.php"]);
        assert!(found.uncertain.is_empty());
    }

    #[test]
    fn a_call_on_a_subclass_that_inherits_the_method_is_a_certain_caller() {
        // `Repository::getOne` — a minta `(?-i)` jelzője nem zárhatja ki a kisbetűs metódusnevű rokon-keresést
        let mut base = FileGraphBuilder::new("/p/app/Repository.php");
        base.namespace_if_unset(Some("App".to_owned()));
        base.container(container("class", "Repository"));
        base.method(method("Repository", "getOne", 3));
        let base = base.build();
        let mut child = FileGraphBuilder::new("/p/app/PlaylistRepository.php");
        child.namespace_if_unset(Some("App".to_owned()));
        let mut playlist = container("class", "PlaylistRepository");
        playlist.extends = Some(vec!["App\\Repository".to_owned()]);
        child.container(playlist);
        child.container(container("class", "Caller"));
        child.method(method("Caller", "run", 7));
        child.call(
            Call::new("method_call", "getOne", "external_call")
                .at(8)
                .within(Some("Caller".to_owned()), Some("run".to_owned()))
                .resolved(Some("App\\PlaylistRepository::getOne".to_owned())),
        );
        let child = child.build();
        let index = CallerIndex::build([
            ("/p/app/Repository.php", &base),
            ("/p/app/PlaylistRepository.php", &child),
        ]);
        let get_one = base.methods.iter().find(|m| m.name == "getOne").unwrap();
        let found = index
            .definition_callers("/p/app/Repository.php", &base, get_one, 1)
            .unwrap();
        assert_eq!(callers(&found.certain), ["/p/app/PlaylistRepository.php"]);
    }

    #[test]
    fn generated_and_other_language_files_are_not_certain_callers() {
        // a PHP-akció: `WorkOrderController::store`
        let mut php = FileGraphBuilder::new("/p/app/Http/Controllers/WorkOrderController.php");
        php.container(container("class", "WorkOrderController"));
        php.method(method("WorkOrderController", "store", 5));
        let php = php.build();
        // a generált Wayfinder-modul azonos nevű konténere és `store` hivatkozása
        let generated_path = "/p/resources/js/actions/App/Http/Controllers/WorkOrderController.ts";
        let mut generated_ts = FileGraphBuilder::new(generated_path);
        generated_ts.container(container("module", "WorkOrderController"));
        generated_ts.method(method("WorkOrderController", "store", 20));
        generated_ts.method(method("WorkOrderController", "__module__", 1));
        generated_ts.call(call(
            "WorkOrderController",
            "__module__",
            "store",
            "WorkOrderController::store",
            40,
        ));
        let generated_ts = generated_ts.build();
        // kézzel írt, más nyelvű fájl azonos nevű modulja
        let other_path = "/p/resources/js/lib/WorkOrderController.ts";
        let mut other = FileGraphBuilder::new(other_path);
        other.container(container("module", "WorkOrderController"));
        other.method(method("WorkOrderController", "run", 2));
        other.call(call(
            "WorkOrderController",
            "run",
            "store",
            "WorkOrderController::store",
            3,
        ));
        let other = other.build();
        let index = CallerIndex::build([
            ("/p/app/Http/Controllers/WorkOrderController.php", &php),
            (generated_path, &generated_ts),
            (other_path, &other),
        ]);
        let store = &php.methods[0];
        let found = index
            .definition_callers(
                "/p/app/Http/Controllers/WorkOrderController.php",
                &php,
                store,
                2,
            )
            .unwrap();
        assert!(found.certain.is_empty(), "{:?}", found.certain);
        assert!(found.uncertain.is_empty(), "{:?}", found.uncertain);
    }

    /// PHP-osztály `name` néven a megadott metódusokkal és szülővel.
    fn php_class(name: &str, parent: Option<&str>, methods: &[&str]) -> (String, FileGraph) {
        let path = format!("/p/app/{name}.php");
        let mut builder = FileGraphBuilder::new(&path);
        let mut class = container("class", name);
        class.extends = parent.map(|p| vec![p.to_owned()]);
        builder.container(class);
        for (at, method_name) in methods.iter().enumerate() {
            builder.method(method(name, method_name, 3 + at as u32));
        }
        (path, builder.build())
    }

    /// A `Svc::run` hívó: `(fogadó, sor)` párok `method` nevű, feloldatlan fogadójú hívásai.
    fn php_caller(method_name: &str, receivers: &[(&str, u32)]) -> (String, FileGraph) {
        let path = "/p/app/Svc.php".to_owned();
        let mut builder = FileGraphBuilder::new(&path);
        builder.container(container("class", "Svc"));
        builder.method(method("Svc", "run", 5));
        for (on, line) in receivers {
            let mut call = Call::new("method_call", method_name, "external_call")
                .at(*line)
                .within(Some("Svc".to_owned()), Some("run".to_owned()));
            call.on = Some((*on).to_owned());
            builder.call(call);
        }
        (path, builder.build())
    }

    /// Az `Order` definíciójának (valószínű, bizonytalan) hívó-sorai (sorszámok).
    fn split(
        classes: &[(String, FileGraph)],
        caller: &(String, FileGraph),
        method_name: &str,
    ) -> (Vec<u32>, Vec<u32>) {
        let mut all: Vec<(&str, &FileGraph)> =
            classes.iter().map(|(p, g)| (p.as_str(), g)).collect();
        all.push((caller.0.as_str(), &caller.1));
        let index = CallerIndex::build(all);
        let order = &classes[0];
        let target = order
            .1
            .methods
            .iter()
            .find(|m| m.name == method_name)
            .unwrap();
        let found = index
            .definition_callers(&order.0, &order.1, target, 1)
            .unwrap();
        let lines = |rows: &[CallerRow]| -> Vec<u32> { rows.iter().map(|row| row.line).collect() };
        (lines(&found.probable), lines(&found.uncertain))
    }

    #[test]
    fn a_receiver_named_after_the_class_is_probable() {
        // `cancel` két, egymással nem rokon osztályban is van: csak a fogadó neve dönt
        let classes = [
            php_class("Order", None, &["cancel"]),
            php_class("Invoice", None, &["cancel"]),
        ];
        let caller = php_caller("cancel", &[("$order", 8), ("this->order", 9), ("$x", 10)]);
        let (probable, uncertain) = split(&classes, &caller, "cancel");
        assert_eq!(probable, [8, 9]);
        assert_eq!(uncertain, [10]);
    }

    #[test]
    fn a_name_declared_by_one_family_is_probable() {
        let classes = [
            php_class("Order", Some("Base"), &["tidy"]),
            php_class("Base", None, &["tidy"]),
        ];
        let caller = php_caller("tidy", &[("$x", 8)]);
        let (probable, uncertain) = split(&classes, &caller, "tidy");
        assert_eq!(probable, [8]);
        assert!(uncertain.is_empty());
    }

    #[test]
    fn a_common_name_stays_uncertain() {
        let classes = [php_class("Order", None, &["save"])];
        let caller = php_caller("save", &[("$x", 8)]);
        let (probable, uncertain) = split(&classes, &caller, "save");
        assert!(probable.is_empty());
        assert_eq!(uncertain, [8]);
    }

    #[test]
    fn two_unrelated_declaring_classes_stay_uncertain() {
        let classes = [
            php_class("Order", None, &["tidy"]),
            php_class("Invoice", None, &["tidy"]),
        ];
        let caller = php_caller("tidy", &[("$x", 8)]);
        let (probable, uncertain) = split(&classes, &caller, "tidy");
        assert!(probable.is_empty());
        assert_eq!(uncertain, [8]);
    }

    #[test]
    fn a_family_with_call_magic_stays_uncertain() {
        let classes = [php_class("Order", None, &["tidy", "__call"])];
        let caller = php_caller("tidy", &[("$x", 8)]);
        let (probable, uncertain) = split(&classes, &caller, "tidy");
        assert!(probable.is_empty());
        assert_eq!(uncertain, [8]);
    }

    /// A composable (`useX`) belső `load` függvénye és az alias (`return { refresh: load }`); a hívók a
    /// `useX().load` / `useX().refresh` tagot hívják, feloldott és feloldatlan (alias-os) import-céllal is.
    #[test]
    fn a_composable_member_is_called_through_its_result_and_its_aliases() {
        let mut builder = FileGraphBuilder::new("/p/src/useX.js");
        builder.module(Some("src/useX.js".to_owned()));
        builder.container(container("module", "useX"));
        builder.method(method("useX", "useX", 2));
        builder.method(method("useX", "useX.load", 4));
        builder.call(
            Call::new("func_call", "load", "internal_helper")
                .at(9)
                .within(Some("useX".to_owned()), Some("useX".to_owned()))
                .reference()
                .with_args(Some(vec!["refresh".to_owned()])),
        );
        let composable = builder.build();
        let mut builder = FileGraphBuilder::new("/p/src/Page.vue");
        builder.module(Some("src/Page.vue".to_owned()));
        builder.container(container("component", "Page"));
        builder.method(method("Page", "go", 3));
        builder.call(call("Page", "go", "load", "@/useX::useX().load", 4));
        builder.call(call(
            "Page",
            "go",
            "refresh",
            "src/useX.js::useX().refresh",
            5,
        ));
        // a visszaadott érték mélyebb tagja nem a composable hívása
        builder.call(call("Page", "go", "x", "src/useX.js::useX().load.x", 6));
        let page = builder.build();
        let index =
            CallerIndex::build([("/p/src/useX.js", &composable), ("/p/src/Page.vue", &page)]);
        let load = composable
            .methods
            .iter()
            .find(|m| m.name == "useX.load")
            .unwrap();
        let pattern = definition_pattern(&composable, load);
        assert!(pattern.contains(r"useX\(\)\.(load|refresh)"), "{pattern}");
        let found = index
            .definition_callers("/p/src/useX.js", &composable, load, 1)
            .unwrap();
        assert_eq!(
            found.certain.iter().map(|row| row.line).collect::<Vec<_>>(),
            [4, 5]
        );
        assert!(found.uncertain.is_empty());
    }
}
