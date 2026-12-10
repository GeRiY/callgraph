//! Kotlin a valódi binárissal: a módosító kulcsszó azonosítóként (`var open = false`) nem töri szét a vázlatot,
//! és a property-getter `[get]` jelölést kap (nem keveredik az azonos nevű függvénnyel).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "callgraph-kt-soft-{id}-{}-{}",
            std::process::id(),
            {
                static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            }
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn show(file: &Path) -> (String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .arg("show")
        .arg(file)
        .env("CALLGRAPH_LANG", "en")
        .env("CALLGRAPH_UPDATE_CHECK", "0")
        .output()
        .expect("callgraph runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn a_local_named_open_keeps_the_outline_whole() {
    let dir = TempDir::new();
    let file = dir.write(
        "Repro.kt",
        "package x\nfun a() { var open = false; open = true }\nfun b() = 1\n",
    );
    let (out, err) = show(&file);
    assert!(out.contains("a()  L2-2"), "{out}");
    assert!(out.contains("b()  L3-3"), "{out}");
    assert!(!out.contains("[static]"), "{out}");
    let all = format!("{out}{err}");
    assert!(!all.to_lowercase().contains("syntax error"), "{all}");
}

#[test]
fn a_property_getter_is_marked_with_get() {
    let dir = TempDir::new();
    let file = dir.write(
        "ChatListState.kt",
        "package x\n\ndata class ChatListState(val chats: List<Chat>) {\n    val unread: Int\n        get() = chats.count { !it.read }\n\n    fun unread(chat: Chat): Boolean = !chat.read\n}\n",
    );
    let (out, _) = show(&file);
    assert!(out.contains("unread: Int  L4-5 [get]"), "{out}");
    assert!(out.contains("unread@L7()  L7-7"), "{out}");
}
