//! A `--grep` találatok céljainak definíció-sorai (`def <fájl>:<sor> <Konténer>::<név>(<paraméterek>)`): a hívók
//! mellett az is látszik, hol van a hívott definíció. A keresés a lekérdezett hatókör (szűrés előtti) gráfjain megy,
//! ezért a gráfos és a gráf nélküli úton ugyanazt adja; a hatókörön kívüli (vagy külső: framework, csomag)
//! definícióhoz nincs sor. Csak a feloldott cél (`Ns\Osztály::metódus`, `modul.ts::név`) és a puszta nevű
//! függvényhívás (`format_price(...)`, konténer nélküli definícióra) kap sort; ha egy célra több definíció illik
//! (azonos rövid nevű típusok), mindegyik `?` jelöléssel áll. A definíciót csak a hívó nyelvcsaládjának fájljaiban
//! keressük (a Rust `Store::find` hívása nem a Swift `Store.find` definícióját jelenti).
//!
//! A saját példányon át hívott metódus (`$this->m()`, `this.m()`, `self.m()`) feloldás nélkül is kap sort: a hívó
//! típusának saját (akár privát) definíciója a hívó fájljából, ennek híján az örökölt. Az örökölt definíciót (a
//! típus trait-jei, utána a szülője) a feloldott `Ns\Osztály::m` cél is megkapja, ha az osztály maga nem
//! definiálja a metódust (`$order->recalc()`, ahol a `recalc` az `Order` trait-jében áll).

use super::QueryResult;
use crate::index::{UNKNOWN_RECEIVER, plain_name, symbol_key};
use crate::model::{Call, Container, FileGraph, Method};
use crate::query::filter::receiver_target;

/// Legfeljebb ennyi cél kap definíció-sort (a többi célt egy `def … +N more targets` sor jelzi, keresés nélkül).
const MAX_TARGETS: usize = 6;
/// Egy (többértelmű) célhoz legfeljebb ennyi jelölt.
const MAX_CANDIDATES: usize = 3;
/// Az öröklési lánc (trait-ek, szülők) bejárásának legnagyobb mélysége.
const MAX_ANCESTORS: usize = 8;

/// Egy keresett cél.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Wanted {
    /// Feloldott cél: `App\Models\Order::save`, `resources/js/api/orders.ts::cancelOrder`, `App\Events\Placed`.
    Key(String),
    /// Puszta nevű függvényhívás (`format_price`): konténer nélküli definíciót keres.
    Function(String),
    /// A saját példányon át hívott metódus (`$this->m()`): a hívó fájlja, típusa és a metódus neve.
    Own {
        file: String,
        container: String,
        name: String,
    },
}

/// A fájl nyelvcsaládja a kiterjesztésből (a JS / TS / Vue egy család, a `.blade.php` PHP).
fn family(file: &str) -> String {
    let ext = std::path::Path::new(file)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" | "vue" => "js".to_owned(),
        ext if crate::lang::filetype::is_php_ext(ext) => "php".to_owned(),
        _ => ext,
    }
}

/// A hívás keresett célja; a feloldatlan fogadójú metódushívásnak (`$x->save()`, `?::save`) nincs.
fn wanted(graph: &FileGraph, call: &Call) -> Option<Wanted> {
    if call.is_dynamic() {
        return None;
    }
    // `$this->m()`: a hívó típusán keressük (a `receiver_target` szűri a nem saját példányos és az összetett célt)
    if receiver_target(graph, call).is_some() {
        return Some(Wanted::Own {
            file: graph.file.clone(),
            container: plain_name(call.container.as_deref()?).to_owned(),
            name: call.target.clone(),
        });
    }
    if let Some(resolved) = call.resolved.as_deref() {
        return (!resolved.starts_with(UNKNOWN_RECEIVER))
            .then(|| Wanted::Key(resolved.trim_start_matches('\\').to_owned()));
    }
    let plain =
        !call.target.is_empty() && call.target.chars().all(|c| c.is_alphanumeric() || c == '_');
    (call.kind == "func_call" && plain).then(|| Wanted::Function(call.target.clone()))
}

/// Illik-e a metódus-definíció a feloldott célra: a PHP `Ns\Osztály::név` (névtér nélkül `Osztály::név`, `név`), a
/// JS / TS / Vue modul-kulcsos `út.ts::név` / `út.ts::Osztály.név`, vagy a `…::Típus::név` végződés (Rust).
fn defines(graph: &FileGraph, method: &Method, key: &str) -> bool {
    let name = plain_name(&method.name);
    // minden alak a névre végződik: a legtöbb definíció itt kiesik (szöveg-építés nélkül)
    if !key.ends_with(name) {
        return false;
    }
    let container = method.container.as_deref().map(plain_name);
    let namespace = graph.namespace.as_deref().unwrap_or_default();
    if symbol_key(namespace, container, name) == key {
        return true;
    }
    if let Some(module) = graph.module.as_deref() {
        let hit = key
            .strip_prefix(module)
            .and_then(|rest| rest.strip_prefix("::"))
            .is_some_and(|rest| {
                rest == name || container.is_some_and(|c| rest == format!("{c}.{name}"))
            });
        if hit {
            return true;
        }
    }
    container.is_some_and(|c| {
        let tail = format!("{c}::{name}");
        key == tail || key.ends_with(&format!("::{tail}"))
    })
}

/// A definíció sora a `def ` előtag nélkül: `fájl:sor Konténer::név(paraméterek): típus`.
fn method_line(graph: &FileGraph, method: &Method) -> String {
    let owner = method
        .container
        .as_deref()
        .map(|container| format!("{}::", plain_name(container)))
        .unwrap_or_default();
    let returns = method
        .return_type
        .as_deref()
        .map(|ty| format!(": {ty}"))
        .unwrap_or_default();
    format!(
        "{}:{} {owner}{}({}){returns}",
        graph.file,
        method.line,
        plain_name(&method.name),
        method.params.join(", ")
    )
}

/// A típus `name` nevű saját metódusainak sorai (a fájl `container` konténerében).
fn own_methods(graph: &FileGraph, container: &str, name: &str) -> Vec<String> {
    graph
        .methods
        .iter()
        .filter(|method| {
            plain_name(&method.name) == name
                && method.container.as_deref().map(plain_name) == Some(container)
        })
        .map(|method| method_line(graph, method))
        .collect()
}

/// A típus a hatókörben a teljes neve (`Ns\Osztály`) szerint, a `language` nyelvcsalád fájljaiban.
fn type_in<'a>(
    scope: &[&'a FileGraph],
    language: &str,
    fqn: &str,
) -> Option<(&'a FileGraph, &'a Container)> {
    let fqn = fqn.trim_start_matches('\\');
    scope
        .iter()
        .copied()
        .filter(|graph| family(&graph.file) == language)
        .find_map(|graph| {
            let namespace = graph.namespace.as_deref().unwrap_or_default();
            graph
                .containers
                .iter()
                .find(|container| symbol_key(namespace, None, plain_name(&container.name)) == fqn)
                .map(|container| (graph, container))
        })
}

/// A `container` örökölt `name` metódusának sorai a feloldás sorrendjében: a trait-jei (és azok ősei), utána a
/// szülője ugyanígy; az első találat nyer. A hatókörön kívüli ősnél a lánc megszakad.
fn inherited(
    scope: &[&FileGraph],
    language: &str,
    container: &Container,
    name: &str,
    seen: &mut Vec<String>,
) -> Vec<String> {
    if seen.len() >= MAX_ANCESTORS {
        return Vec::new();
    }
    let parents = [&container.traits, &container.extends];
    for parent in parents.into_iter().flatten().flatten() {
        if seen.contains(parent) {
            continue;
        }
        seen.push(parent.clone());
        let Some((graph, ancestor)) = type_in(scope, language, parent) else {
            continue;
        };
        let own = own_methods(graph, plain_name(&ancestor.name), name);
        if !own.is_empty() {
            return own;
        }
        let deeper = inherited(scope, language, ancestor, name, seen);
        if !deeper.is_empty() {
            return deeper;
        }
    }
    Vec::new()
}

/// A saját példányon át hívott metódus definíciója: a hívó fájljának típusában, ennek híján az ősökben.
fn own_candidates(
    scope: &[&FileGraph],
    language: &str,
    file: &str,
    container: &str,
    name: &str,
) -> Vec<String> {
    let Some(graph) = scope.iter().find(|graph| graph.file == file) else {
        return Vec::new();
    };
    let own = own_methods(graph, container, name);
    if !own.is_empty() {
        return own;
    }
    graph
        .containers
        .iter()
        .find(|c| plain_name(&c.name) == container)
        .map(|c| inherited(scope, language, c, name, &mut Vec::new()))
        .unwrap_or_default()
}

/// Egy cél definíciói a hatókör `language` nyelvcsaládú fájljaiban (a `def ` előtag nélküli sorok, ismétlődés
/// nélkül).
fn candidates(scope: &[&FileGraph], target: &Wanted, language: &str) -> Vec<String> {
    if let Wanted::Own {
        file,
        container,
        name,
    } = target
    {
        return own_candidates(scope, language, file, container, name);
    }
    let mut found: Vec<String> = Vec::new();
    let mut push = |line: String| {
        if !found.contains(&line) {
            found.push(line);
        }
    };
    for graph in scope.iter().filter(|graph| family(&graph.file) == language) {
        match target {
            Wanted::Key(key) => {
                for method in graph.methods.iter().filter(|m| defines(graph, m, key)) {
                    push(method_line(graph, method));
                }
                // a típus maga a cél (`new Order`, `Order::class`): a konténer sora
                // Twig: a cél maga a sablon (`extends` / `include`): a sablon sora, hogy a `← templates/x.twig` sorok is
                // saját definíció alatt álljanak
                let view = graph.containers.first().filter(|_| {
                    key.ends_with(".twig")
                        && (graph.file == *key || graph.file.ends_with(&format!("/{key}")))
                });
                if let Some(view) = view {
                    push(format!("{}:1 template {}", graph.file, view.name));
                }
                let namespace = graph.namespace.as_deref().unwrap_or_default();
                let typed = key.contains('\\') && !key.contains("::");
                for container in graph.containers.iter().filter(|_| typed) {
                    if symbol_key(namespace, None, plain_name(&container.name)) == *key {
                        push(format!(
                            "{}:{} {} {}",
                            graph.file,
                            container.line,
                            container.kind,
                            plain_name(&container.name)
                        ));
                    }
                }
            }
            Wanted::Function(name) => {
                let free = graph
                    .methods
                    .iter()
                    .filter(|m| m.container.is_none() && plain_name(&m.name) == name);
                for method in free {
                    push(method_line(graph, method));
                }
            }
            Wanted::Own { .. } => {}
        }
    }
    // `Ns\Osztály::m`, de az osztály maga nem definiálja: az örökölt (trait / szülő) definíció
    if let (true, Wanted::Key(key)) = (found.is_empty(), target)
        && let Some((owner, name)) = key.rsplit_once("::")
        && let Some((_, container)) = type_in(scope, language, owner)
    {
        return inherited(scope, language, container, name, &mut Vec::new());
    }
    found
}

/// A találatok (`hits`) céljainak definíció-sorai a hatókör gráfjaiból, a célok első előfordulásának sorrendjében.
pub(super) fn lines(scope: &[&FileGraph], hits: &[QueryResult]) -> Vec<String> {
    // (cél, a hívó fájl nyelvcsaládja)
    let mut targets: Vec<(Wanted, String)> = Vec::new();
    for row in hits {
        let language = family(&row.graph.file);
        for call in &row.graph.calls {
            let Some(target) = wanted(&row.graph, call) else {
                continue;
            };
            if !targets
                .iter()
                .any(|(seen, of)| *seen == target && *of == language)
            {
                targets.push((target, language.clone()));
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    let mut listed = 0usize;
    let mut more = 0usize;
    for (at, (target, language)) in targets.iter().enumerate() {
        if listed == MAX_TARGETS {
            more = targets.len() - at;
            break;
        }
        let found = candidates(scope, target, language);
        if found.is_empty() {
            continue;
        }
        let mark = if found.len() > 1 { "  ?" } else { "" };
        let before = out.len();
        for line in found.iter().take(MAX_CANDIDATES) {
            let line = format!("def {line}{mark}");
            if !out.contains(&line) {
                out.push(line);
            }
        }
        // a keretet csak az új sort adó cél fogyasztja (két cél ugyanarra a trait-definícióra: egy sor)
        if out.len() > before {
            listed += 1;
        }
    }
    if more > 0 {
        out.push(crate::tf!(
            "def … +{more} more targets (narrow the pattern)",
            "def … +{more} további cél (szűkítsd a mintát)"
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::php::PhpBackend;

    fn php(path: &str, text: &str) -> FileGraph {
        PhpBackend::with_defaults()
            .analyze_source(path, text.as_bytes())
            .graph
    }

    fn hit(graph: FileGraph) -> QueryResult {
        QueryResult::new(graph, None)
    }

    #[test]
    fn a_resolved_method_and_a_bare_function_get_their_definition_line() {
        let repo = php(
            "/p/app/Repo.php",
            "<?php\nnamespace App;\n\nclass Repo\n{\n    public function find(int $id): array\n    {\n        return [];\n    }\n}\n",
        );
        let helpers = php(
            "/p/lib/helpers.php",
            "<?php\n\nfunction format_price(float $amount): string\n{\n    return (string) $amount;\n}\n",
        );
        let user = php(
            "/p/app/User.php",
            "<?php\nnamespace App;\n\nclass User\n{\n    private Repo $repo;\n\n    public function run(): string\n    {\n        $this->repo->find(1);\n        return format_price(1.0);\n    }\n}\n",
        );
        let scope = [&repo, &helpers, &user];
        let out = lines(&scope, &[hit(user.clone())]);
        assert_eq!(
            out,
            [
                "def /p/app/Repo.php:6 Repo::find(int $id): array",
                "def /p/lib/helpers.php:3 format_price(float $amount): string",
            ],
        );
    }

    #[test]
    fn an_unknown_receiver_or_an_outside_definition_gets_no_line() {
        let user = php(
            "/p/app/User.php",
            "<?php\nnamespace App;\n\nuse Vendor\\Client;\n\nclass User\n{\n    public function run($x, Client $client)\n    {\n        $x->save();\n        $client->send();\n    }\n}\n",
        );
        let scope = [&user];
        assert!(lines(&scope, &[hit(user.clone())]).is_empty());
    }

    #[test]
    fn an_own_receiver_call_finds_the_private_and_the_trait_definition() {
        let totals = php(
            "/p/app/HasTotals.php",
            "<?php\nnamespace App;\n\ntrait HasTotals\n{\n    public function recalc(int $x): int\n    {\n        return $x;\n    }\n}\n",
        );
        let order = php(
            "/p/app/Order.php",
            "<?php\nnamespace App;\n\nclass Order\n{\n    use HasTotals;\n\n    public function save(): void\n    {\n        $this->recalc(1);\n    }\n}\n",
        );
        let invoice = php(
            "/p/app/Invoice.php",
            "<?php\nnamespace App;\n\nclass Invoice\n{\n    public function run(Order $o): void\n    {\n        $this->recalc(2);\n        $o->recalc(3);\n    }\n\n    private function recalc(int $y): int\n    {\n        return $y;\n    }\n}\n",
        );
        let scope = [&totals, &order, &invoice];
        // a privát saját definíció; az `Order::recalc` feloldott cél a trait definíciójára mutat
        assert_eq!(
            lines(&scope, &[hit(invoice.clone())]),
            [
                "def /p/app/Invoice.php:12 Invoice::recalc(int $y): int",
                "def /p/app/HasTotals.php:6 HasTotals::recalc(int $x): int",
            ],
        );
        // `$this->recalc()` az osztályban, amely a trait-et használja: a trait definíciója (egyszer)
        assert_eq!(
            lines(&scope, &[hit(order.clone()), hit(invoice.clone())]),
            [
                "def /p/app/HasTotals.php:6 HasTotals::recalc(int $x): int",
                "def /p/app/Invoice.php:12 Invoice::recalc(int $y): int",
            ],
        );
        // a hatókörön kívüli trait-hez nincs sor
        assert!(lines(&[&order], &[hit(order.clone())]).is_empty());
    }

    #[test]
    fn two_definitions_of_one_target_are_both_marked() {
        let one = php(
            "/p/a/Invoice.php",
            "<?php\nnamespace App;\n\nclass Invoice\n{\n    public function total(): int\n    {\n        return 1;\n    }\n}\n",
        );
        let mut other = one.clone();
        other.file = "/p/b/Invoice.php".to_owned();
        let user = php(
            "/p/app/User.php",
            "<?php\nnamespace App;\n\nclass User\n{\n    public function run(Invoice $invoice): int\n    {\n        return $invoice->total();\n    }\n}\n",
        );
        let scope = [&one, &other, &user];
        let out = lines(&scope, &[hit(user.clone())]);
        assert_eq!(
            out,
            [
                "def /p/a/Invoice.php:6 Invoice::total(): int  ?",
                "def /p/b/Invoice.php:6 Invoice::total(): int  ?",
            ],
        );
    }
}
