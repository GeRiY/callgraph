//! A `--grep` találatok céljainak definíció-sorai (`def <fájl>:<sor> <Konténer>::<név>(<paraméterek>)`): a hívók
//! mellett az is látszik, hol van a hívott definíció. A keresés a lekérdezett hatókör (szűrés előtti) gráfjain megy,
//! ezért a gráfos és a gráf nélküli úton ugyanazt adja; a hatókörön kívüli (vagy külső: framework, csomag)
//! definícióhoz nincs sor. Csak a feloldott cél (`Ns\Osztály::metódus`, `modul.ts::név`) és a puszta nevű
//! függvényhívás (`format_price(...)`, konténer nélküli definícióra) kap sort; ha egy célra több definíció illik
//! (azonos rövid nevű típusok), mindegyik `?` jelöléssel áll. A definíciót csak a hívó nyelvcsaládjának fájljaiban
//! keressük (a Rust `Store::find` hívása nem a Swift `Store.find` definícióját jelenti).

use super::QueryResult;
use crate::index::{UNKNOWN_RECEIVER, plain_name, symbol_key};
use crate::model::{Call, FileGraph, Method};

/// Legfeljebb ennyi cél kap definíció-sort (a többi célt egy `def … +N more targets` sor jelzi, keresés nélkül).
const MAX_TARGETS: usize = 6;
/// Egy (többértelmű) célhoz legfeljebb ennyi jelölt.
const MAX_CANDIDATES: usize = 3;

/// Egy keresett cél.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Wanted {
    /// Feloldott cél: `App\Models\Order::save`, `resources/js/api/orders.ts::cancelOrder`, `App\Events\Placed`.
    Key(String),
    /// Puszta nevű függvényhívás (`format_price`): konténer nélküli definíciót keres.
    Function(String),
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
        _ => ext,
    }
}

/// A hívás keresett célja; a feloldatlan fogadójú metódushívásnak (`$x->save()`, `?::save`) nincs.
fn wanted(call: &Call) -> Option<Wanted> {
    if call.is_dynamic() {
        return None;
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

/// Egy cél definíciói a hatókör `language` nyelvcsaládú fájljaiban (a `def ` előtag nélküli sorok, ismétlődés
/// nélkül).
fn candidates(scope: &[&FileGraph], target: &Wanted, language: &str) -> Vec<String> {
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
        }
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
            let Some(target) = wanted(call) else {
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
        listed += 1;
        let mark = if found.len() > 1 { "  ?" } else { "" };
        for line in found.iter().take(MAX_CANDIDATES) {
            let line = format!("def {line}{mark}");
            if !out.contains(&line) {
                out.push(line);
            }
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
