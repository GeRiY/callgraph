//! Módosító kulcsszavak azonosítóként (`var open = false`, `fun open()`, `open = true`), a fogadó típusa a
//! függvény-paraméterből és a `remember { Foo() }` helyi változóból, és a property-getter jelölése.

use crate::core::SourceFile;
use crate::lang::Language;
use crate::lang::kotlin::{GETTER_KIND, KotlinFrontend};
use crate::model::FileGraph;

fn graph_of(name: &str, source: &str) -> FileGraph {
    KotlinFrontend::with_defaults()
        .analyze(&SourceFile::new(
            &format!("/p/{name}"),
            source.as_bytes().to_vec(),
            None,
        ))
        .unwrap()
        .graph
}

fn method_names(g: &FileGraph) -> Vec<&str> {
    g.methods.iter().map(|m| m.name.as_str()).collect()
}

#[test]
fn a_local_named_open_does_not_break_the_file() {
    let g = graph_of(
        "Repro.kt",
        "package x\nfun a() { var open = false; open = true }\nfun b() = 1\n",
    );
    assert!(g.parse_errors.is_empty(), "{:?}", g.parse_errors);
    assert_eq!(method_names(&g), ["a", "b"]);
    // a helyi változó nem lesz fájl-szintű property
    assert!(g.properties.is_empty(), "{:?}", g.properties);
}

#[test]
fn modifier_words_work_as_locals_properties_functions_and_arguments() {
    let source = r#"package x

class Panel(private val final: Boolean) {
    private var open = false
    val inline: Int = 1
    protected open var sealed = 0

    fun open() {
        open = true
        show(open = !open, private = 1)
    }

    fun toggle() {
        var override by remember { mutableStateOf(false) }
        val (public, internal) = pair()
        if (open) close() else open = false
        items.forEach { abstract -> abstract.suspend() }
        lateinit = this.open
        return
    }

    fun close() {}
}

fun tailrec(vararg external: Int) = external.size
"#;
    let g = graph_of("Panel.kt", source);
    assert!(g.parse_errors.is_empty(), "{:?}", g.parse_errors);
    let panel: Vec<&str> = g
        .methods
        .iter()
        .filter(|m| m.container.as_deref() == Some("Panel"))
        .map(|m| m.name.as_str())
        .collect();
    assert_eq!(
        panel,
        ["constructor", "open", "toggle", "close"],
        "{:?}",
        g.methods
    );
    assert!(
        g.methods.iter().any(|m| m.name == "tailrec"),
        "{:?}",
        g.methods
    );
    let props: Vec<&str> = g
        .properties
        .iter()
        .filter(|p| p.container.as_deref() == Some("Panel"))
        .map(|p| p.name.as_str())
        .collect();
    for name in ["open", "inline", "sealed"] {
        assert!(props.contains(&name), "{name}: {props:?}");
    }
    // a valódi módosítók megmaradnak
    let sealed = g.properties.iter().find(|p| p.name == "sealed").unwrap();
    assert_eq!(sealed.visibility, "protected");
    let show = g.calls.iter().find(|c| c.target == "show").unwrap();
    assert_eq!(show.caller.as_deref(), Some("open"));
    assert!(
        g.calls
            .iter()
            .any(|c| c.target == "close" && c.caller.as_deref() == Some("toggle")),
        "{:?}",
        g.calls
    );
}

#[test]
fn parameter_and_remembered_receivers_are_resolved() {
    let source = r#"package x

@Composable
fun AppNavHost(navController: NavHostController, chatList: ChatListStore) {
    var open by remember { mutableStateOf(false) }
    val drafts = remember(navController) { DraftStore() }
    NavHost(navController, startDestination = "list") {
        composable("chat/{id}") { entry ->
            val chatId = entry.arguments?.getString("id") ?: ""
            LaunchedEffect(chatId) {
                chatList.markRead(chatId)
                drafts.clear(chatId)
            }
            if (open) open = false
        }
    }
}
"#;
    let g = graph_of("AppNavHost.kt", source);
    assert!(g.parse_errors.is_empty(), "{:?}", g.parse_errors);
    let mark = g
        .calls
        .iter()
        .find(|c| c.target == "chatList.markRead")
        .unwrap_or_else(|| panic!("{:?}", g.calls));
    assert_eq!(mark.resolved.as_deref(), Some("ChatListStore::markRead"));
    assert_eq!(mark.caller.as_deref(), Some("AppNavHost"));
    let clear = g
        .calls
        .iter()
        .find(|c| c.target == "drafts.clear")
        .unwrap_or_else(|| panic!("{:?}", g.calls));
    assert_eq!(clear.resolved.as_deref(), Some("DraftStore::clear"));
}

#[test]
fn a_property_getter_is_marked_apart_from_a_same_named_function() {
    let source = r#"package x

data class ChatListState(val chats: List<Chat>) {
    val unread: Int
        get() = chats.count { !it.read }

    fun unread(chat: Chat): Boolean = !chat.read
}
"#;
    let g = graph_of("ChatListState.kt", source);
    let getter = g
        .methods
        .iter()
        .find(|m| m.name == "unread")
        .unwrap_or_else(|| panic!("{:?}", g.methods));
    assert_eq!(getter.kind.as_deref(), Some(GETTER_KIND));
    assert_eq!(getter.return_type.as_deref(), Some("Int"));
    let function = g
        .methods
        .iter()
        .find(|m| m.name.starts_with("unread@"))
        .unwrap_or_else(|| panic!("{:?}", g.methods));
    assert_eq!(function.kind.as_deref(), Some("method"));
}
