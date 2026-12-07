//! Procedurális PHP-nézet a parancssorból (valódi binárissal): a `<?php ?>` körüli HTML látható szövege, az
//! interpolált sztring és a `"$row[status]"` csupasz kulcs is megtalálható a `--strings` keresésben, PHP-sorszámmal.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

const VIEW: &str = "<?php $row = load(); ?>\n<div class=\"order\">\n  <h2>Szállítási cím</h2>\n  <span><?= $row['status'] ?></span>\n</div>\n<?php\n$msg = \"Rendelés: $row[status]\";\n";

struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        // tesztenként külön mappa: a párhuzamos tesztek nem törlik egymás alól
        let root =
            std::env::temp_dir().join(format!("callgraph-phpview-{}-{name}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let project = Self(root.canonicalize().unwrap());
        fs::write(project.0.join("order.php"), VIEW).unwrap();
        project
    }

    fn run(&self, args: &[&str], graph: bool) -> String {
        let mut command = Command::new(env!("CARGO_BIN_EXE_callgraph"));
        command
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_STATS", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH");
        if !graph {
            command.env("CALLGRAPH_NO_GRAPH", "1");
        }
        let out = command.output().expect("callgraph runs");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().replace('\\', "/")
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn inline_html_heading_is_found_with_its_php_line() {
    let project = Project::new("heading");
    for graph in [true, false] {
        let out = project.run(&["show", ".", "--strings", "Szállítási"], graph);
        assert!(out.contains("Szállítási cím"), "{graph}: {out}");
        assert!(out.contains("L3"), "{graph}: {out}");
        // inline HTML: a literál helyett a levágott forrássor
        assert!(
            out.contains("L3 __top__ <h2>Szállítási cím</h2>"),
            "{graph}: {out}"
        );
    }
}

/// A normál PHP-literál találata változatlan: idézett érték, nem forrássor.
#[test]
fn php_literal_match_still_prints_only_the_quoted_value() {
    let project = Project::new("literal-unchanged");
    for graph in [true, false] {
        let out = project.run(&["show", ".", "--strings", "Rendelés"], graph);
        assert!(
            out.contains("L7 __top__ \"Rendelés: $row[status]\""),
            "{graph}: {out}"
        );
        assert!(!out.contains("$msg ="), "{graph}: {out}");
    }
}

#[test]
fn interpolated_text_and_bare_key_are_found() {
    let project = Project::new("interpolated");
    for graph in [true, false] {
        let out = project.run(&["show", ".", "--strings", "status"], graph);
        assert!(out.contains("L7"), "{graph}: {out}");
        let out = project.run(&["show", ".", "--strings", "Rendelés"], graph);
        assert!(out.contains("Rendelés: "), "{graph}: {out}");
        assert!(out.contains("L7"), "{graph}: {out}");
    }
}

/// Az interpolált sztring nyers forrásként van tárolva (`$row[status]` a helyén), és a változók nélküli alakkal
/// is megtalálható.
#[test]
fn interpolated_text_is_found_raw_and_without_its_variables() {
    let project = Project::new("interpolated-raw");
    fs::write(
        project.0.join("count.php"),
        "<?php\n$n = 3;\n$msg = \"kész: $n kulcs\";\n$err = \"Order $n not found\";\n",
    )
    .unwrap();
    for graph in [true, false] {
        for query in ["kész: $n", "kész: kulcs"] {
            let out = project.run(&["show", ".", "--strings", query], graph);
            assert!(
                out.contains("kész: $n kulcs") && out.contains("L3"),
                "{graph}: {query}: {out}"
            );
        }
        let out = project.run(&["show", ".", "--strings", "Order not found"], graph);
        assert!(out.contains("Order $n not found"), "{graph}: {out}");
    }
}
