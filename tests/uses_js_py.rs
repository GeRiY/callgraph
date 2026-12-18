//! `callgraph show --uses <X>` JS / TS / Vue és Python forrással: kitalált mintaprojekt (a tesztben írva) — TS interfész
//! és Vue SFC (`defineProps`, template-olvasás, `v-model` írás, script-írás), sima JS objektum-kulcs, Python osztályok
//! `self.status` írásokkal és egy másik osztály azonos nevű mezőjével.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const TYPES: &str = "export interface Order {
  id: number;
  status: string;
}
export interface Ticket {
  status: string;
}
";

const FORM: &str = "<template>
  <div>
    <span>{{ order.status }}</span>
    <input v-model=\"form.status\" />
    <p v-for=\"t in tickets\">{{ t.status }}</p>
  </div>
</template>

<script setup lang=\"ts\">
import { ref } from 'vue';
import type { Order, Ticket } from '../types';

const props = defineProps<{ order: Order; tickets: Ticket[] }>();
const form = ref<Order>({ id: 1, status: 'new' });

function close() {
  form.value.status = 'closed';
  props.order.status = 'x';
}
</script>
";

const API: &str = "export function save(api, order) {
  return api.post('/orders', { status: order.status });
}
";

const BUILDER: &str = "from dataclasses import dataclass


class ReportBuilder:
    status: str = \"new\"

    def __init__(self):
        self.status = \"new\"

    def build(self):
        self.status = \"built\"
        return self.status


class PdfBuilder(ReportBuilder):
    def finish(self):
        self.status = \"done\"


class Exporter:
    def __init__(self):
        self.status = \"idle\"

    def run(self):
        self.status = \"running\"
        return self.status


def report(builder: ReportBuilder, other):
    builder.status = \"x\"
    print(other.status)
    data = {\"status\": 1}
    return data[\"status\"]
";

struct Project(PathBuf);

impl Project {
    fn files(files: &[(&str, &str)]) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "callgraph-uses-jspy-{}-{nanos}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        for (path, text) in files {
            let full = dir.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }
        Self(dir.canonicalize().unwrap())
    }

    /// `show <args> --project <dir>`; Windowson `\` az elválasztó: az elvárt sorok `/`-rel vannak írva.
    fn run(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .arg("show")
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH")
            .output()
            .expect("callgraph runs");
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

fn project() -> Project {
    Project::files(&[
        ("resources/js/types.ts", TYPES),
        ("resources/js/Pages/OrderForm.vue", FORM),
        ("resources/js/api.js", API),
        ("services/report/builder.py", BUILDER),
    ])
}

#[test]
fn a_ts_type_member_lists_the_vue_and_script_touches_of_typed_receivers_only() {
    let out = project().run(&["--uses", "Order.status"]);
    assert!(
        out.starts_with("uses Order.status · def 1 · write 3 · key 1 · tpl 1\n"),
        "{out}"
    );
    assert!(
        out.contains("def   resources/js/types.ts:3 Order field\n"),
        "{out}"
    );
    // a script-írás: `ref<Order>()` változó (`.value`) és a `defineProps` prop-ja (`props.order`)
    assert!(
        out.contains("write resources/js/Pages/OrderForm.vue:17 close =\n"),
        "{out}"
    );
    assert!(
        out.contains("write resources/js/Pages/OrderForm.vue:18 close =\n"),
        "{out}"
    );
    // a `v-model` írás, a template-olvasás a prop típusából
    assert!(
        out.contains("write resources/js/Pages/OrderForm.vue:4 v-model\n"),
        "{out}"
    );
    assert!(
        out.contains("tpl   resources/js/Pages/OrderForm.vue:3 order.status\n"),
        "{out}"
    );
    // az objektum-literál kulcsa az `Order`-t említő fájlban
    assert!(
        out.contains("key   resources/js/Pages/OrderForm.vue:14\n"),
        "{out}"
    );
    // a `Ticket.status` (interfész-mező, `v-for` alias) nem az `Order`-é; a másik fájl nem említi az osztályt
    assert!(!out.contains("types.ts:6"), "{out}");
    assert!(!out.contains("OrderForm.vue:5"), "{out}");
    assert!(!out.contains("api.js"), "{out}");
    assert!(!out.contains('?'), "{out}");
}

#[test]
fn a_bare_name_lists_plain_js_reads_and_object_keys() {
    let out = project().run(&["--uses", "status"]);
    assert!(out.contains("read  resources/js/api.js:2 save\n"), "{out}");
    assert!(out.contains("key   resources/js/api.js:2 save\n"), "{out}");
    assert!(
        out.contains("def   resources/js/types.ts:6 Ticket field\n"),
        "{out}"
    );
}

#[test]
fn a_python_member_separates_the_class_from_another_class_with_the_same_field() {
    let out = project().run(&["--uses", "ReportBuilder.status"]);
    assert!(
        out.starts_with("uses ReportBuilder.status · def 1 · write 4 · read 2 · key 2\n"),
        "{out}"
    );
    assert!(
        out.contains("def   services/report/builder.py:5 ReportBuilder field\n"),
        "{out}"
    );
    // `self` az osztályban és a leszármazottban, az annotált paraméter: biztos
    for line in [
        "write services/report/builder.py:8 ReportBuilder.__init__ =\n",
        "write services/report/builder.py:11 ReportBuilder.build =\n",
        "write services/report/builder.py:17 PdfBuilder.finish =\n",
        "write services/report/builder.py:30 report =\n",
        "read  services/report/builder.py:12 ReportBuilder.build\n",
    ] {
        assert!(out.contains(line), "{line}{out}");
    }
    // ismeretlen fogadó: `?`; az `Exporter.status` sehol sem biztos (kimarad)
    assert!(
        out.contains("read  services/report/builder.py:31 report ?\n"),
        "{out}"
    );
    for line in ["builder.py:22", "builder.py:25", "builder.py:26"] {
        assert!(!out.contains(line), "{line}{out}");
    }
    // dict-kulcs és szubscript-kulcs
    assert!(out.contains("key   services/report/builder.py:32"), "{out}");
    assert!(out.contains("key   services/report/builder.py:33"), "{out}");
}

#[test]
fn a_quoted_name_finds_python_and_js_string_keys() {
    let out = project().run(&["--uses", "'status'"]);
    assert!(out.contains("key   services/report/builder.py:32"), "{out}");
    assert!(out.contains("builder.py:33"), "{out}");
    assert!(!out.contains("write"), "{out}");
}

#[test]
fn an_unknown_class_in_a_non_php_project_gets_the_one_line_answer() {
    let out = project().run(&["--uses", "Nope.status"]);
    assert!(
        out.starts_with("Nope.status: no touchpoint found (searched "),
        "{out}"
    );
    assert!(!out.contains("PHP"), "{out}");
    assert_eq!(out.lines().count(), 1, "{out}");
}

const THEME: &str = "export const theme = { primaryColor: \"#123\", spacing: 4 };
    export function pad() { return theme.spacing * 2; }
    ";

const SAMPLES: &str = "export function BarSamples() { return 1; }
    ";

const DRAW: &str = "import { BarSamples } from '../charts/BarSamples';
    import { theme } from '../charts/theme';
    export function draw() {
      const { spacing } = theme;
      theme.spacing = 8;
      return BarSamples() + spacing;
    }
    ";

const CARD: &str = "<template>
      <BarSamples />
    </template>
    <script setup>
    import BarSamples from '../charts/BarSamples.vue';
    </script>
    ";

const CSS: &str = ":root { --z-modal: 100; --shadow-card: 0 1px 2px #000; }
    .card { box-shadow: var(--shadow-card); z-index: var(--z-modal); }
    ";

fn charts() -> Project {
    Project::files(&[
        ("src/charts/theme.js", THEME),
        ("src/charts/BarSamples.js", SAMPLES),
        ("src/maps/draw.js", DRAW),
        ("src/maps/Card.vue", CARD),
        ("src/css/app.css", CSS),
    ])
}

#[test]
fn an_object_const_member_lists_key_reads_writes_and_destructuring_without_php() {
    let out = charts().run(&["--uses", "theme.spacing"]);
    assert!(!out.contains("PHP"), "{out}");
    assert!(out.contains("key   src/charts/theme.js:1"), "{out}");
    assert!(out.contains("read  src/charts/theme.js:2 pad\n"), "{out}");
    assert!(out.contains("write src/maps/draw.js:5 draw =\n"), "{out}");
    assert!(out.contains("read  src/maps/draw.js:4 draw\n"), "{out}");
}

#[test]
fn a_bare_js_name_lists_def_import_call_and_component_tags() {
    let out = charts().run(&["--uses", "BarSamples"]);
    assert!(
        out.contains("def   src/charts/BarSamples.js:1 function\n"),
        "{out}"
    );
    assert!(
        out.contains("import src/maps/draw.js:1 from '../charts/BarSamples'\n"),
        "{out}"
    );
    assert!(out.contains("call  src/maps/draw.js:6 draw\n"), "{out}");
    assert!(
        out.contains("tpl   src/maps/Card.vue:2 <BarSamples>\n"),
        "{out}"
    );
}

const VUE_CARD: &str = "<template><div class=\"card-box\">c</div></template>
<style scoped>
.card-box { color: red; }
</style>
";

const VUE_PAGE: &str = "<template><Card /><XyzCard /></template>
<script>
import Card from \"../comp/Card.vue\";
import XyzCard from \"../comp/XyzCard.vue\";
export default { components: { Card } };
</script>
";

fn vue_project() -> Project {
    Project::files(&[
        ("src/comp/Card.vue", VUE_CARD),
        ("src/comp/XyzCard.vue", "<template><b /></template>\n"),
        ("src/comp/Page.vue", VUE_PAGE),
    ])
}

#[test]
fn a_component_name_lists_every_kind_by_whole_name_and_ends_with_a_reliability_line() {
    let out = vue_project().run(&["--uses", "Card"]);
    assert!(out.contains("import src/comp/Page.vue:3 "), "{out}");
    assert!(
        out.contains("register src/comp/Page.vue:5 components"),
        "{out}"
    );
    assert!(out.contains("tpl"), "{out}");
    assert!(!out.contains("XyzCard"), "{out}");
    assert!(out.ends_with("0 other references\n"), "{out}");
}

#[test]
fn a_file_path_lists_its_importers_and_component_usages() {
    let out = vue_project().run(&["--uses", "src/comp/Card.vue"]);
    assert!(out.contains("import src/comp/Page.vue:3 "), "{out}");
    assert!(out.contains("register src/comp/Page.vue:5"), "{out}");
    assert!(out.contains("tpl"), "{out}");
    assert!(!out.contains("XyzCard"), "{out}");
}

#[test]
fn strings_find_import_paths_and_css_rules_next_to_each_other() {
    let out = vue_project().run(&["--strings", "comp/Card.vue"]);
    assert!(out.contains("import src/comp/Page.vue:3 "), "{out}");
    let out = vue_project().run(&["--strings", "card-box"]);
    assert!(
        out.contains("css    src/comp/Card.vue:3 .card-box {"),
        "{out}"
    );
}

#[test]
fn a_vue_outline_lists_the_style_block_and_its_selectors() {
    let out = vue_project().run(&["src/comp/Card.vue"]);
    assert!(out.contains("<style scoped>  L2-4"), "{out}");
    assert!(out.contains(".card-box L3"), "{out}");
}

#[test]
fn a_custom_property_pattern_lists_its_definition_and_uses() {
    let out = charts().run(&["--strings", "--z-modal"]);
    assert!(out.starts_with("--z-modal · def 1 · use 1\n"), "{out}");
    assert!(
        out.contains("def  src/css/app.css:1 :root { --z-modal: 100;"),
        "{out}"
    );
    assert!(out.contains("use  src/css/app.css:2 "), "{out}");
}

#[test]
fn a_strings_search_without_a_hit_points_to_the_key_search() {
    let out = charts().run(&["--strings", "spacing"]);
    assert!(out.starts_with("(no matches)"), "{out}");
    assert!(
        out.contains("not a string literal; found as key/identifier in "),
        "{out}"
    );
    assert!(out.contains("→ search kind=uses pattern=spacing"), "{out}");
}

#[test]
fn uses_takes_a_custom_property_and_rejects_free_text_in_one_line() {
    let out = charts().run(&["--uses=--z-modal"]);
    assert!(out.starts_with("--z-modal · def 1 · use 1\n"), "{out}");
    let out = charts().run(&["--uses", "--z-modal"]);
    assert!(out.starts_with("--z-modal · def 1 · use 1\n"), "{out}");
    let out = charts().run(&["--uses", "two words here"]);
    assert_eq!(
        out,
        "uses takes one name (or obj.prop); for text use kind=strings\n"
    );
}
