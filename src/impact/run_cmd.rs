//! A futtatandó tesztek kész parancssora (`run: php artisan test --filter 'test_a|test_b'`), ha a projektből
//! kiderül a tesztfuttató: Laravel (`php artisan test`), Pest, PHPUnit (a `composer.json`-ból), pytest (a
//! konfigurációjából), Cargo, Vitest / Jest (a `package.json`-ból), Go (`go.mod`). Ismeretlen futtatónál nincs sor.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

/// Ennél több tesztnévnél a szűrő a teszt-osztályokra / -fájlokra vált (vagy az egész csomagra).
const MAX_NAMES: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Runner {
    Artisan,
    Pest,
    PhpUnit,
    Pytest,
    Cargo,
    Vitest,
    Jest,
    Go,
}

/// A projekt tesztfuttatói, nyelvenként a legjobb.
#[derive(Debug, Default)]
struct Runners {
    php: Option<Runner>,
    python: Option<Runner>,
    rust: Option<Runner>,
    js: Option<Runner>,
    go: Option<Runner>,
}

fn read(root: &Path, name: &str) -> String {
    std::fs::read_to_string(root.join(name)).unwrap_or_default()
}

fn detect(root: &Path) -> Runners {
    let composer = read(root, "composer.json");
    let php = if composer.contains("\"laravel/framework\"") {
        Some(Runner::Artisan)
    } else if composer.contains("\"pestphp/pest\"") {
        Some(Runner::Pest)
    } else if composer.contains("\"phpunit/phpunit\"") {
        Some(Runner::PhpUnit)
    } else {
        None
    };
    let pytest = ["pytest.ini", "conftest.py", "tests/conftest.py"]
        .iter()
        .any(|name| root.join(name).is_file())
        || [
            "pyproject.toml",
            "setup.cfg",
            "tox.ini",
            "requirements.txt",
            "requirements-dev.txt",
            "requirements_dev.txt",
        ]
        .iter()
        .any(|name| read(root, name).contains("pytest"));
    let package = read(root, "package.json");
    let js = if package.contains("\"vitest\"") {
        Some(Runner::Vitest)
    } else if package.contains("\"jest\"") {
        Some(Runner::Jest)
    } else {
        None
    };
    Runners {
        php,
        python: pytest.then_some(Runner::Pytest),
        rust: root.join("Cargo.toml").is_file().then_some(Runner::Cargo),
        js,
        go: root.join("go.mod").is_file().then_some(Runner::Go),
    }
}

/// A tesztfájl futtatója a kiterjesztéséből.
fn runner_of(runners: &Runners, path: &str) -> Option<Runner> {
    let extension = path
        .rsplit_once('.')
        .map_or(String::new(), |(_, ext)| ext.to_ascii_lowercase());
    match extension.as_str() {
        "php" => runners.php,
        "py" => runners.python,
        "rs" => runners.rust,
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "vue" => runners.js,
        "go" => runners.go,
        _ => None,
    }
}

/// Egy futtató tesztjei: metódus-nevek, a fájl szintű tesztek fájljai és az összes tesztfájl.
#[derive(Default)]
struct Picked {
    names: BTreeSet<String>,
    top_files: BTreeSet<String>,
    files: BTreeSet<String>,
}

/// `a b c`
fn spaced(items: &BTreeSet<String>) -> String {
    items.iter().cloned().collect::<Vec<_>>().join(" ")
}

/// `a|b|c`
fn piped(items: &BTreeSet<String>) -> String {
    items.iter().cloned().collect::<Vec<_>>().join("|")
}

/// A fájl neve kiterjesztés nélkül (`tests/Feature/OrderTest.php` → `OrderTest`).
fn stem(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.split_once('.')
        .map_or(name, |(stem, _)| stem)
        .to_owned()
}

/// A Go-tesztfájl csomagja (`pkg/cart/cart_test.go` → `./pkg/cart`).
fn go_package(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, _)) => format!("./{dir}"),
        None => ".".to_owned(),
    }
}

fn command(runner: Runner, picked: &Picked) -> String {
    let many = picked.names.len() > MAX_NAMES;
    match runner {
        Runner::Artisan | Runner::Pest | Runner::PhpUnit => {
            let base = match runner {
                Runner::Artisan => "php artisan test",
                Runner::Pest => "vendor/bin/pest",
                _ => "vendor/bin/phpunit",
            };
            let mut line = base.to_owned();
            if !picked.names.is_empty() {
                // sok név: a teszt-osztályok (a PHPUnit-szűrő az osztálynévre is illeszkedik)
                let filter = if many {
                    piped(&picked.files.iter().map(|file| stem(file)).collect())
                } else {
                    piped(&picked.names)
                };
                let _ = write!(line, " --filter '{filter}'");
            }
            // a fájl szintű (Pest-closure) tesztek: a fájljuk
            if !picked.top_files.is_empty() && runner != Runner::PhpUnit {
                let _ = write!(line, " {}", spaced(&picked.top_files));
            }
            line
        }
        Runner::Pytest => {
            if many || !picked.top_files.is_empty() {
                format!("pytest {}", spaced(&picked.files))
            } else {
                let names: Vec<String> = picked.names.iter().cloned().collect();
                format!("pytest -k '{}'", names.join(" or "))
            }
        }
        Runner::Cargo => match picked.names.len() {
            0 => "cargo test".to_owned(),
            1 => format!("cargo test {}", spaced(&picked.names)),
            // sok név: az egész (a szűrő-lista túl hosszú lenne)
            _ if many => "cargo test".to_owned(),
            _ => format!("cargo test -- {}", spaced(&picked.names)),
        },
        Runner::Vitest | Runner::Jest => {
            let base = if runner == Runner::Vitest {
                "npx vitest run"
            } else {
                "npx jest"
            };
            if picked.files.len() > MAX_NAMES {
                base.to_owned()
            } else {
                format!("{base} {}", spaced(&picked.files))
            }
        }
        Runner::Go => {
            let packages: BTreeSet<String> =
                picked.files.iter().map(|file| go_package(file)).collect();
            if many || picked.names.is_empty() {
                format!("go test {}", spaced(&packages))
            } else {
                format!(
                    "go test -run '^({})$' {}",
                    piped(&picked.names),
                    spaced(&packages)
                )
            }
        }
    }
}

/// A tesztek (`(projekt-relatív fájl, név)`; `__top__`: a fájl felső szintje) parancssorai futtatónként; a nem
/// futtatható nevek (segédek) és az ismeretlen futtatójú fájlok kimaradnak.
pub(crate) fn commands<'a>(
    root: &Path,
    tests: impl IntoIterator<Item = (&'a str, &'a str, bool)>,
) -> Vec<String> {
    let runners = detect(root);
    let mut by_runner: Vec<(Runner, Picked)> = Vec::new();
    for (file, name, attribute_test) in tests {
        if !attribute_test && !super::test_reach::runnable_name(file, name) {
            continue;
        }
        let Some(runner) = runner_of(&runners, file) else {
            continue;
        };
        let at = match by_runner.iter().position(|(seen, _)| *seen == runner) {
            Some(at) => at,
            None => {
                by_runner.push((runner, Picked::default()));
                by_runner.len() - 1
            }
        };
        let picked = &mut by_runner[at].1;
        picked.files.insert(file.to_owned());
        if name == "__top__" {
            picked.top_files.insert(file.to_owned());
        } else {
            picked.names.insert(name.to_owned());
        }
    }
    by_runner.sort_by_key(|(runner, _)| *runner);
    by_runner
        .iter()
        .map(|(runner, picked)| command(*runner, picked))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picked(names: &[&str], files: &[&str]) -> Picked {
        Picked {
            names: names.iter().map(|n| (*n).to_owned()).collect(),
            top_files: BTreeSet::new(),
            files: files.iter().map(|f| (*f).to_owned()).collect(),
        }
    }

    #[test]
    fn commands_follow_the_runner() {
        let php = picked(
            &["test_place", "test_cancel"],
            &["tests/Feature/OrderTest.php"],
        );
        assert_eq!(
            command(Runner::Artisan, &php),
            "php artisan test --filter 'test_cancel|test_place'"
        );
        assert_eq!(
            command(Runner::Pest, &php),
            "vendor/bin/pest --filter 'test_cancel|test_place'"
        );
        let py = picked(&["test_a", "test_b"], &["tests/test_x.py"]);
        assert_eq!(command(Runner::Pytest, &py), "pytest -k 'test_a or test_b'");
        let rs = picked(&["totals_add_up"], &["src/cart.rs"]);
        assert_eq!(command(Runner::Cargo, &rs), "cargo test totals_add_up");
        let js = picked(&[], &["src/cart.test.ts"]);
        assert_eq!(
            command(Runner::Vitest, &js),
            "npx vitest run src/cart.test.ts"
        );
        let go = picked(&["TestTotal"], &["pkg/cart/cart_test.go"]);
        assert_eq!(
            command(Runner::Go, &go),
            "go test -run '^(TestTotal)$' ./pkg/cart"
        );
    }

    #[test]
    fn many_php_names_filter_by_class() {
        let names: Vec<String> = (0..25).map(|n| format!("test_{n}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let php = picked(&refs, &["tests/A/OneTest.php", "tests/B/TwoTest.php"]);
        assert_eq!(
            command(Runner::Artisan, &php),
            "php artisan test --filter 'OneTest|TwoTest'"
        );
    }

    #[test]
    fn unknown_runner_gives_no_command() {
        let root = std::env::temp_dir().join("callgraph-run-cmd-none-xyz");
        assert!(
            commands(
                &root,
                [("tests/Feature/OrderTest.php", "test_place", false)]
            )
            .is_empty()
        );
    }
}
