//! `--strings` a `.vue` template HTML-attribútumaira (valódi binárissal): az attribútum neve (`data-foo`,
//! `data-testid`, a kötött `:data-state`), az értéke és a `név="érték"` alak is megtalálható, `név="érték"`
//! soralakkal; a regex-minta két szó közti pontja szó szerinti (`orders.show|orders.cancel`).

use std::fs;
use std::path::PathBuf;
use std::process::Command;

const ROWS: &str = "<script setup>\nconst props = defineProps({ orders: Array });\nfunction open(o) {\n  return route('orders.show', o.id);\n}\n</script>\n\n<template>\n  <table data-foo class=\"rows\">\n    <tr v-for=\"o in props.orders\" :key=\"o.id\" data-testid=\"order-row\" :data-state=\"o.status\" @click=\"open(o)\">\n      <td><a :href=\"route('orders.cancel', o.id)\">x</a></td>\n    </tr>\n  </table>\n</template>\n";

/// Egy string, ami a `.` helyettesítőjére illene (`orders/show`), de a szó közti pont szó szerinti.
const PAGES: &str = "export const page = 'Orders/Show';\n";

struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        // tesztenként külön mappa: a párhuzamos tesztek nem törlik egymás alól
        let root =
            std::env::temp_dir().join(format!("callgraph-vueattrs-{}-{name}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let project = Self(root.canonicalize().unwrap());
        fs::write(project.0.join("Rows.vue"), ROWS).unwrap();
        fs::write(project.0.join("pages.js"), PAGES).unwrap();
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
fn template_attribute_names_and_values_are_found() {
    let project = Project::new("names");
    for graph in [true, false] {
        // érték nélküli attribútum: csak a neve
        let out = project.run(&["show", ".", "--strings", "data-foo"], graph);
        assert!(out.contains("L9 Rows::template data-foo"), "{graph}: {out}");
        // a név: a teljes `név="érték"` alak
        let out = project.run(&["show", ".", "--strings", "data-testid"], graph);
        assert!(
            out.contains("L10 Rows::template data-testid=\"order-row\""),
            "{graph}: {out}"
        );
        // az érték: ugyanaz a sor, egyszer (nem ismétlődik a puszta `"order-row"` literállal)
        let out = project.run(&["show", ".", "--strings", "order-row"], graph);
        assert!(
            out.contains("L10 Rows::template data-testid=\"order-row\""),
            "{graph}: {out}"
        );
        assert_eq!(out.matches("L10 ").count(), 1, "{graph}: {out}");
        // kötött attribútum: a neve kereshető, a kifejezése nem szöveg
        let out = project.run(&["show", ".", "--strings", "data-state"], graph);
        assert!(
            out.contains("L10 Rows::template :data-state=\"o.status\""),
            "{graph}: {out}"
        );
        let out = project.run(&["show", ".", "--strings", "o.status"], graph);
        assert!(out.contains("(no matches)"), "{graph}: {out}");
    }
}

#[test]
fn a_regex_of_route_names_keeps_the_dot_between_words_literal() {
    let project = Project::new("regex");
    for graph in [true, false] {
        let out = project.run(
            &["show", ".", "--strings", "orders.show|orders.cancel"],
            graph,
        );
        assert!(out.contains("\"orders.show\""), "{graph}: {out}");
        assert!(out.contains("\"orders.cancel\""), "{graph}: {out}");
        assert!(!out.contains("Orders/Show"), "{graph}: {out}");
        let out = project.run(&["show", ".", "--strings", "orders\\.(show|cancel)"], graph);
        assert!(out.contains("\"orders.show\""), "{graph}: {out}");
        assert!(out.contains("\"orders.cancel\""), "{graph}: {out}");
    }
}
