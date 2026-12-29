//! `callgraph locate`: kiindulópont-kereső egy kis PHP + Vue projekten — a legjobb fájl elöl, indoklással; `--all`;
//! a találat nélküli és a túl általános kifejezések; a `.callgraphignore`-ral kizárt, a generált és a bináris fájl
//! sosem jelenik meg; a projekt-gráffal és nélküle (`CALLGRAPH_NO_GRAPH=1`) azonos a kimenet.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

struct Project(PathBuf);

impl Project {
    fn empty() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "callgraph-locate-{id}-{}-{}",
            std::process::id(),
            {
                static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            }
        ));
        fs::create_dir_all(&root).unwrap();
        Self(root.canonicalize().unwrap())
    }

    /// A visszatérítéses mintaprojekt.
    fn refunds() -> Self {
        let project = Self::empty();
        project.write(
            "app/Http/Controllers/RefundController.php",
            "<?php\nnamespace App\\Http\\Controllers;\n\nuse App\\Services\\RefundService;\n\nclass RefundController\n{\n    public function __construct(private RefundService $service)\n    {\n    }\n\n    public function store(int $id)\n    {\n        return $this->service->processRefund($id);\n    }\n}\n",
        );
        project.write(
            "app/Services/RefundService.php",
            "<?php\nnamespace App\\Services;\n\nclass RefundService\n{\n    public function processRefund(int $id): string\n    {\n        return 'done';\n    }\n}\n",
        );
        project.write(
            "app/Jobs/RefundJob.php",
            "<?php\nnamespace App\\Jobs;\n\nuse App\\Services\\RefundService;\n\nclass RefundJob\n{\n    public function handle(): void\n    {\n        (new RefundService())->processRefund(1);\n    }\n}\n",
        );
        project.write(
            "app/Models/Order.php",
            "<?php\nnamespace App\\Models;\n\nclass Order\n{\n    public function paid()\n    {\n        return $this->where('payment_status', 'paid');\n    }\n}\n",
        );
        project.write(
            "database/migrations/2024_01_10_add_refunds_table.php",
            "<?php\n\nfunction up()\n{\n    return 'refund_reason';\n}\n",
        );
        project.write(
            "resources/js/pages/checkout.vue",
            "<template>\n  <button @click=\"submit\">Pay</button>\n</template>\n\n<script setup>\nimport api from '../api';\n\nfunction submit() {\n  api.refund(1);\n}\n</script>\n",
        );
        // kizárt / generált / bináris: a nevük illeszkedne, de nem jelenhetnek meg
        project.write(".callgraphignore", "md\n");
        project.write(
            "docs/refund.md",
            "# Refund\n\nprocessRefund RefundController\n",
        );
        project.write(
            "dist/refund.min.js",
            "function processRefund(){return 'refund'}\n",
        );
        let binary = project.0.join("assets/refund.js");
        fs::create_dir_all(binary.parent().unwrap()).unwrap();
        fs::write(binary, b"refund processRefund\0\x01\x02\xff\xfe binary").unwrap();
        project
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn command(&self, args: &[&str], graph: bool) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_callgraph"));
        command
            .arg("locate")
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH");
        if !graph {
            command.env("CALLGRAPH_NO_GRAPH", "1");
        }
        command.output().expect("callgraph runs")
    }

    fn run(&self, args: &[&str], graph: bool) -> String {
        let out = self.command(args, graph);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const TERMS: [&str; 5] = [
    "RefundController",
    "processRefund",
    "refund",
    "payment_status",
    "checkout.vue",
];

/// A rangsor fájl-sorai (`1. út  ★★★`): az utak mindig a gyökérhez relatívan (a `root:` sor után), `/`-rel.
fn ranked(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|line| line.split_once(". "))
        .filter(|(n, _)| n.parse::<usize>().is_ok())
        .map(|(_, rest)| rest.split("  ").next().unwrap_or(rest))
        .map(|path| path.replace('\\', "/"))
        .collect()
}

#[test]
fn the_best_starting_file_comes_first_with_its_reasons() {
    let project = Project::refunds();
    let out = project.run(&TERMS, true);
    assert!(
        out.contains("locate: 5 terms · ") && out.contains(" files · start here ↓"),
        "{out}"
    );
    let files = ranked(&out);
    assert_eq!(
        files.first().map(String::as_str),
        Some("app/Http/Controllers/RefundController.php"),
        "{out}"
    );
    assert!(files.len() <= 5, "{out}");
    assert!(
        files.contains(&"app/Services/RefundService.php".to_owned()),
        "{out}"
    );
    assert!(
        files.contains(&"resources/js/pages/checkout.vue".to_owned()),
        "{out}"
    );
    assert!(out.contains("class RefundController  L6-16"), "{out}");
    assert!(out.contains("(exact class)"), "{out}");
    assert!(
        out.contains("RefundService::processRefund()  L6-9  callers: "),
        "{out}"
    );
    assert!(out.contains("(exact method)"), "{out}");
    // a metódus-sor a tárolóval minősítve (PHP: `::`)
    assert!(!out.contains("\n   processRefund()"), "{out}");
    assert!(
        out.contains("file name  ← \"checkout.vue\" (file name)"),
        "{out}"
    );
    assert!(out.contains("★★★"), "{out}");
    // a gyökér egyszer, elöl; utána minden út relatív
    // Windowson a kanonikus út `\\?\C:\…`, a kiírt gyökér `C:\…` (a callgraph a verbatim-előtagot elhagyja)
    let full = project.0.display().to_string();
    let root = match full.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_owned(),
        _ => full,
    };
    assert!(out.lines().next().unwrap().starts_with("root: "), "{out}");
    assert_eq!(out.matches(&root).count(), 1, "{out}");
    // a hat találó fájlból öt látszik
    assert!(out.contains("more: --all (6 files)"), "{out}");
    assert!(!out.contains("no match:"), "{out}");
}

#[test]
fn all_lists_every_matching_file() {
    let project = Project::refunds();
    let out = project.run(&[&TERMS[..], &["--all"]].concat(), true);
    let files = ranked(&out);
    assert_eq!(files.len(), 6, "{out}");
    // a csak az általános kifejezésre (név-részlettel) illő fájl a végén: a ritka kifejezés (`payment_status`)
    // stringje többet ér
    assert_eq!(
        files.last().map(String::as_str),
        Some("database/migrations/2024_01_10_add_refunds_table.php"),
        "{out}"
    );
    assert!(out.contains("'payment_status'  L8"), "{out}");
    assert!(out.contains("(string)"), "{out}");
    assert!(
        out.contains("add_refunds_table.php") && out.contains("(name part)"),
        "{out}"
    );
    assert!(!out.contains("more: --all"), "{out}");
}

#[test]
fn ignored_generated_and_binary_files_never_appear() {
    let project = Project::refunds();
    for graph in [true, false] {
        let out = project.run(&["refund", "processRefund", "--all"], graph);
        for name in ["docs/refund.md", "dist/refund.min.js", "assets/refund.js"] {
            assert!(!out.contains(name), "{name} (graph: {graph}):\n{out}");
        }
    }
}

#[test]
fn unknown_terms_are_listed_and_a_typo_free_term_still_matches() {
    let project = Project::refunds();
    let out = project.run(&["zzzunknownzzz", "RefundService"], true);
    assert!(out.contains("no match: zzzunknownzzz"), "{out}");
    assert_eq!(
        ranked(&out).first().map(String::as_str),
        Some("app/Services/RefundService.php"),
        "{out}"
    );
    let none = project.run(&["zzzunknownzzz"], true);
    // a `root:` sor után (találat nélkül is)
    assert!(none.starts_with("root: "), "{none}");
    let head = none.lines().nth(1).unwrap_or("");
    assert!(
        head.starts_with("locate: 1 terms · no match in the project map"),
        "{none}"
    );
    assert!(ranked(&none).is_empty(), "{none}");
}

#[test]
fn a_term_in_too_many_files_is_called_too_general() {
    let project = Project::empty();
    for i in 0..32 {
        project.write(
            &format!("app/Items/Item{i}.php"),
            &format!(
                "<?php\nclass Item{i}\n{{\n    public function handle()\n    {{\n        return 1;\n    }}\n}}\n"
            ),
        );
    }
    let out = project.run(&["handle"], true);
    assert!(out.contains("too general"), "{out}");
    assert!(out.contains(": handle"), "{out}");
    assert_eq!(ranked(&out).len(), 5, "{out}");
    assert!(out.contains("more: --all (32 files)"), "{out}");
}

#[test]
fn the_project_graph_and_the_no_graph_path_give_the_same_answer() {
    let project = Project::refunds();
    let args = [&TERMS[..], &["--all"]].concat();
    let cold = project.run(&args, true);
    let warm = project.run(&args, true);
    let analyzed = project.run(&args, false);
    assert_eq!(cold, warm);
    assert_eq!(cold, analyzed);
    // egy szerkesztés a következő hívásban látszik (a térkép a változott fájlra frissül)
    project.write(
        "app/Services/PaymentGateway.php",
        "<?php\nclass PaymentGateway\n{\n    public function chargeRefund()\n    {\n        return 'payment_status';\n    }\n}\n",
    );
    let after = project.run(&["PaymentGateway"], true);
    assert_eq!(
        ranked(&after).first().map(String::as_str),
        Some("app/Services/PaymentGateway.php"),
        "{after}"
    );
}

#[test]
fn usage_errors() {
    let project = Project::empty();
    // egy ismeretlen `--név` kifejezés (CSS-változó), nem hiba; az egy kötőjeles ismeretlen kapcsoló igen
    for args in [&[][..], &["--all"][..], &["x", "-b"][..]] {
        let out = project.command(args, true);
        assert!(!out.status.success(), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("callgraph locate <term>"), "{args:?}: {err}");
    }
}

#[test]
fn ui_text_only_results_say_there_is_no_code_match() {
    let project = Project::empty();
    project.write(
        "lang/hu/passwords.php",
        "<?php\nreturn ['sent' => 'Elküldtük a jelszó-visszaállító levelet.'];\n",
    );
    project.write(
        "app/Mail/ResetPasswordMail.php",
        "<?php\nnamespace App\\Mail;\nclass ResetPasswordMail\n{\n    public function build() {}\n}\n",
    );
    let out = project.run(&["levelet"], true);
    assert!(
        out.contains("no code match: every file below matches only string literals / UI text"),
        "{out}"
    );
    assert_eq!(
        ranked(&out).first().map(String::as_str),
        Some("lang/hu/passwords.php"),
        "the UI-text list stays: {out}"
    );
    let out = project.run(&["ResetPasswordMail", "levelet"], true);
    assert!(!out.contains("no code match"), "{out}");
}

/// Egy fájl indoklás-sorai a kimenetben (a fájl-sor utáni, behúzott sorok), behúzás nélkül.
fn rows_of(out: &str, path: &str) -> Vec<String> {
    let marker = format!(". {path}  ");
    out.lines()
        .skip_while(|line| !line.replace('\\', "/").contains(&marker))
        .skip(1)
        .take_while(|line| line.starts_with("   "))
        .map(|line| line.trim().to_owned())
        .collect()
}

/// Egy kis Python-projekt: a `confusion_matrix` definíciója három hívó függvénnyel ugyanabban a fájlban, egy
/// példával és egy teszttel.
fn metrics() -> Project {
    let project = Project::empty();
    project.write(
        "metrics/classification.py",
        "def confusion_matrix(y):\n    return y\n\n\ndef cohen_kappa_score(y):\n    return confusion_matrix(y)\n\n\ndef matthews_corrcoef(y):\n    c = confusion_matrix(y)\n    return confusion_matrix(c)\n\n\ndef balanced_accuracy_score(y):\n    names = ['SimpleScorer']\n    return confusion_matrix(y)\n",
    );
    project.write(
        "metrics/tests/test_classification.py",
        "from metrics.classification import confusion_matrix\n\n\ndef test_confusion_matrix_binary():\n    assert confusion_matrix(1)\n",
    );
    project.write(
        "examples/plot.py",
        "from metrics.classification import confusion_matrix\n\nLABEL = 'SimpleScorer'\n\n\ndef main():\n    return confusion_matrix(2)\n",
    );
    project
}

#[test]
fn string_rows_name_the_enclosing_function() {
    let project = metrics();
    let out = project.run(&["confusion_matrix", "SimpleScorer", "--all"], true);
    // függvényen belül: a függvény neve; modulszinten: csak a sor
    assert!(
        out.contains(
            "'SimpleScorer'  L15 in balanced_accuracy_score()  ← \"SimpleScorer\" (string)"
        ),
        "{out}"
    );
    assert!(
        out.contains("'SimpleScorer'  L3  ← \"SimpleScorer\" (string)"),
        "{out}"
    );
}

#[test]
fn call_rows_are_split_by_the_calling_function() {
    let project = metrics();
    let out = project.run(&["confusion_matrix", "SimpleScorer", "--all"], true);
    let top = rows_of(&out, "metrics/classification.py");
    for row in [
        "cohen_kappa_score()  L6  calls confusion_matrix  ← \"confusion_matrix\" (call)",
        "matthews_corrcoef()  L10, L11  calls confusion_matrix  ← \"confusion_matrix\" (call)",
        "balanced_accuracy_score()  L16  calls confusion_matrix  ← \"confusion_matrix\" (call)",
    ] {
        assert!(top.iter().any(|line| line == row), "{row}: {out}");
    }
    // a régi, cél szerint összevont sor (más függvények sorai az első hívó neve alatt) nincs többé
    assert!(!out.contains("L6, L10"), "{out}");
}

#[test]
fn caller_samples_start_with_the_own_file_and_count_tests() {
    let project = metrics();
    let out = project.run(&["confusion_matrix", "SimpleScorer", "--all"], true);
    assert!(
        out.contains(
            "confusion_matrix()  L1-2  callers: 5 (cohen_kappa_score, matthews_corrcoef, balanced_accuracy_score, plot.py::main +1 tests)"
        ),
        "{out}"
    );
}

#[test]
fn the_top_file_gets_the_most_rows_and_a_weak_file_one() {
    let project = metrics();
    let out = project.run(&["confusion_matrix", "SimpleScorer", "--all"], true);
    assert_eq!(
        ranked(&out).first().map(String::as_str),
        Some("metrics/classification.py"),
        "{out}"
    );
    // az első fájl: definíció, string és a három hívó függvény sora
    assert_eq!(rows_of(&out, "metrics/classification.py").len(), 5, "{out}");
    // a ★★ fájl: kifejezésenként egy sor
    assert_eq!(rows_of(&out, "examples/plot.py").len(), 2, "{out}");
    // a ★ fájl: egyetlen sor
    let test = rows_of(&out, "metrics/tests/test_classification.py");
    assert_eq!(test.len(), 1, "{out}");
}

#[test]
fn a_directory_name_counts_as_a_weaker_file_name() {
    let project = Project::empty();
    project.write(
        "serverless/apis/recommend/opensearch/article_analyze.py",
        "def handler():\n    return 1\n",
    );
    project.write(
        "serverless/crawler/store.py",
        "def put():\n    return 'opensearch client'\n",
    );
    project.write(
        "serverless/crawler/opensearch.py",
        "def connect():\n    return 2\n",
    );
    let out = project.run(&["OpenSearch", "--all"], true);
    // a fájlnév a legerősebb, utána a mappanév, végül a string
    assert_eq!(
        ranked(&out),
        [
            "serverless/crawler/opensearch.py",
            "serverless/apis/recommend/opensearch/article_analyze.py",
            "serverless/crawler/store.py",
        ],
        "{out}"
    );
    assert!(
        out.contains("dir opensearch/  ← \"OpenSearch\" (path)"),
        "{out}"
    );
}

#[test]
fn an_over_general_term_counts_only_next_to_a_specific_one() {
    let project = Project::empty();
    project.write(
        "extras/groups.py",
        "class DynamicGroup:\n    def clean(self):\n        return 1\n",
    );
    project.write(
        "guides/notes.py",
        "def describe():\n    return 'DynamicGroup overview'\n",
    );
    for i in 0..34 {
        project.write(
            &format!("forms/form{i}.py"),
            &format!("class Form{i}:\n    def clean(self):\n        return {i}\n"),
        );
    }
    let out = project.run(&["DynamicGroup", "clean"], true);
    let files = ranked(&out);
    // a `clean`-t csak definiáló 34 űrlap nem előzi meg a pontosabb kifejezést említő fájlt
    assert_eq!(
        files.iter().take(2).collect::<Vec<_>>(),
        ["extras/groups.py", "guides/notes.py"],
        "{out}"
    );
    assert!(out.contains("(exact class)"), "{out}");
    assert!(out.contains("DynamicGroup.clean()  L2-3"), "{out}");
    assert!(out.contains("too general"), "{out}");
    assert!(out.contains("more: --all (36 files)"), "{out}");
    // pontosabb kifejezés nélkül az általános kifejezés a régi módon rangsorol
    let alone = project.run(&["clean"], true);
    assert_eq!(ranked(&alone).len(), 5, "{alone}");
}

/// Túl általános kifejezés: az alap kimenet 5 fájl, a záró sorban a találatok mappánként; `--all`-lal az első öt
/// fájl után fájlonként egy indoklás-sor (nem több száz sor).
#[test]
fn a_too_general_term_is_capped_and_grouped_by_folder() {
    let project = Project::empty();
    for i in 0..32 {
        project.write(
            &format!("app/Items/Item{i}.php"),
            &format!(
                "<?php\nclass Item{i}\n{{\n    private $data = [];\n    public function data()\n    {{\n        return $this->data;\n    }}\n    public function getData()\n    {{\n        return $this->data();\n    }}\n}}\n"
            ),
        );
    }
    for i in 0..3 {
        project.write(
            &format!("app/Other/Thing{i}.php"),
            &format!(
                "<?php\nclass Thing{i}\n{{\n    public function data()\n    {{\n        return 1;\n    }}\n}}\n"
            ),
        );
    }
    let out = project.run(&["data"], true).replace('\\', "/");
    assert_eq!(ranked(&out).len(), 5, "{out}");
    assert!(out.contains("too general"), "{out}");
    assert!(
        out.contains("by folder: app/Items/ 32 · app/Other/ 3"),
        "{out}"
    );
    assert!(out.contains("more: --all (35 files)"), "{out}");
    let all = project.run(&["data", "--all"], true).replace('\\', "/");
    let files = ranked(&all);
    assert_eq!(files.len(), 35, "{all}");
    for path in files.iter().skip(5) {
        assert_eq!(rows_of(&all, path).len(), 1, "{path}: {all}");
    }
    // a `--all` kimenetben nincs mappánkénti sor (minden fájl látszik)
    assert!(!all.contains("by folder:"), "{all}");
}

/// `--all` sok találatnál: legfeljebb 40 fájl és egy záró sor a le nem írt farokról.
#[test]
fn all_is_capped_at_forty_files_with_a_count_of_the_rest() {
    let project = Project::empty();
    for i in 0..60 {
        project.write(
            &format!("app/Items/Item{i}.php"),
            &format!(
                "<?php\nclass Item{i}\n{{\n    public function data()\n    {{\n        return 1;\n    }}\n}}\n"
            ),
        );
    }
    let all = project.run(&["data", "--all"], true).replace('\\', "/");
    assert_eq!(ranked(&all).len(), 40, "{all}");
    assert!(
        all.contains("… 20 more below score ") && all.contains("(narrow the query)"),
        "{all}"
    );
    assert!(!all.contains("more: --all"), "{all}");
}
/// Android-projekt: a tesztfájl (`ChatListStoreTest.kt`, egy mindkét kifejezést egyesítő tesztnévvel) nem előzi
/// meg a tesztelt forrást, ha az is illik minden kifejezésére; a csak egy hosszabb szó elejére illő string
/// (`unread` ~ `'unreadable image'`) a leggyengébb jel.
#[test]
fn a_kotlin_test_ranks_below_its_source_and_word_parts_in_strings_rank_last() {
    let project = Project::empty();
    project.write(
        "app/src/main/java/x/ChatListStore.kt",
        "package x\n\ndata class ChatListState(val unread: Int = 0)\n\nclass ChatListStore {\n    private var state = ChatListState()\n\n    fun markRead(chatId: String) {\n        prefs.remove(\"chat_read\")\n        state = state.copy(unread = 0)\n    }\n}\n",
    );
    project.write(
        "app/src/test/java/x/ChatListStoreTest.kt",
        "package x\n\nclass ChatListStoreTest {\n    @Test\n    fun unreadIsClearedAfterChatRead() {\n        val store = ChatListStore()\n        store.markRead(\"chat_read\")\n        assertEquals(0, store.unread)\n    }\n}\n",
    );
    project.write(
        "app/src/main/java/x/ImagePreparation.kt",
        "package x\n\nobject ImagePreparation {\n    fun prepare(path: String) {\n        error(\"unreadable image at $path\")\n    }\n}\n",
    );
    let out = project
        .run(&["unread", "chat_read"], true)
        .replace('\\', "/");
    let files = ranked(&out);
    let at = |path: &str| {
        files
            .iter()
            .position(|f| f == path)
            .unwrap_or_else(|| panic!("{path}: {out}"))
    };
    let source = at("app/src/main/java/x/ChatListStore.kt");
    let test = at("app/src/test/java/x/ChatListStoreTest.kt");
    let image = at("app/src/main/java/x/ImagePreparation.kt");
    assert_eq!(source, 0, "{out}");
    assert!(source < test && test < image, "{out}");
    let rows = rows_of(&out, "app/src/main/java/x/ImagePreparation.kt");
    assert!(
        rows.iter()
            .any(|row| row.contains("~ \"unread\" (string, part of a word)")),
        "{out}"
    );
}
