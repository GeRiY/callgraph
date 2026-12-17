//! Fájlrendszer és óra, befecskendezhető (DI) felületen: az éles megvalósítás a lemezre ír, a tesztek memóriában
//! futnak rögzített órával. A generátor minden I/O-ja ezen át megy (`Generator`, `Backups`, osztály-index).

use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};

/// Egy mappa-bejegyzés.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub path: PathBuf,
    pub is_dir: bool,
}

/// A generátor által használt fájlműveletek (abszolút utakkal).
pub trait FileSystem {
    /// A fájl szövege (csak érvényes UTF-8: a nem UTF-8 fájlt nem írjuk vissza átkódolva).
    fn read(&self, path: &Path) -> io::Result<String>;
    /// Felülírja (vagy létrehozza) a fájlt; a szülő mappákat létrehozza.
    fn write(&self, path: &Path, content: &str) -> io::Result<()>;
    /// Csak új fájlt hoz létre: létező fájlra `AlreadyExists` hiba (soha nem ír felül).
    fn create_new(&self, path: &Path, content: &str) -> io::Result<()>;
    fn exists(&self, path: &Path) -> bool;
    fn list(&self, dir: &Path) -> io::Result<Vec<DirEntry>>;
    fn remove(&self, path: &Path) -> io::Result<()>;
    /// Védett-e a fájl (`.callgraphignore` `protect` minta): védettet nem módosítunk.
    fn is_protected(&self, _path: &Path) -> bool {
        false
    }
}

/// Unix-másodperc forrása.
pub trait Clock {
    fn now_secs(&self) -> u64;
}

/// Az éles fájlrendszer.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealFs;

impl FileSystem for RealFs {
    fn read(&self, path: &Path) -> io::Result<String> {
        std::fs::read_to_string(path)
    }

    fn write(&self, path: &Path, content: &str) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        write_atomic(path, content)
    }

    fn create_new(&self, path: &Path, content: &str) -> io::Result<()> {
        use std::io::Write;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        file.write_all(content.as_bytes())
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<DirEntry>> {
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            // a szimbolikus linket nem követjük (hurok ellen): nem mappa
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            entries.push(DirEntry {
                path: entry.path(),
                is_dir,
            });
        }
        Ok(entries)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)?;
        // a létrehozott fájl által kiürült mappák (`Pages/Fees/`, `src/a/b/`) is mennek; az első nem üres mappánál
        // a `remove_dir` hibát ad, ott megállunk
        let mut dir = path.parent();
        while let Some(d) = dir {
            if std::fs::remove_dir(d).is_err() {
                break;
            }
            dir = d.parent();
        }
        Ok(())
    }

    fn is_protected(&self, path: &Path) -> bool {
        crate::io::is_protected(path)
    }
}

/// Atomikus felülírás: a tartalom egy ideiglenes fájlba kerül ugyanabba a mappába (a jogosultságok a régi fájléi),
/// majd egy átnevezés cseréli le a régit — megszakadt írás (kill, áramszünet, tele lemez) után a fájl vagy a régi,
/// vagy az új, sosem félig írt. Szimbolikus linket (a célja maradjon a helyén) és új fájlt közvetlenül ír; ha az
/// átnevezés nem sikerül (pl. más fájlrendszer), szintén közvetlen írás.
pub(crate) fn write_atomic(path: &Path, content: &str) -> io::Result<()> {
    use std::io::Write;
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => meta,
        _ => return std::fs::write(path, content),
    };
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return std::fs::write(path, content);
    };
    let tmp = dir.join(format!(
        ".{}.callgraph-{}.tmp",
        name.to_string_lossy(),
        std::process::id()
    ));
    let written = (|| -> io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        std::fs::set_permissions(&tmp, meta.permissions())?;
        std::fs::rename(&tmp, path)
    })();
    match written {
        Ok(()) => Ok(()),
        Err(_) => {
            let _ = std::fs::remove_file(&tmp);
            std::fs::write(path, content)
        }
    }
}

/// A rendszeróra.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_secs(&self) -> u64 {
        crate::update::check::now_secs()
    }
}

/// `yyyymmddThhmmss` (UTC) a Unix-másodpercből; a biztonsági mentések nevében ez rendez időrendben.
pub fn stamp(secs: u64) -> String {
    let (year, month, day) = crate::update::usage::civil(i64::try_from(secs / 86_400).unwrap_or(0));
    let rest = secs % 86_400;
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// Mappák, amelyekbe a PHP-fájl bejárás nem lép be.
fn skipped_dir(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "vendor" | "node_modules" | "storage" | "cache")
}

/// A mappa `.php` fájljai lustán (mélységi bejárás, mappánként rendezve): a hívó az első találatnál megállhat, a
/// többi mappát már nem is listázzuk.
pub fn walk_php<'a>(fs: &'a dyn FileSystem, dir: PathBuf) -> impl Iterator<Item = PathBuf> + 'a {
    let mut stack = vec![dir];
    let mut pending: std::vec::IntoIter<PathBuf> = Vec::new().into_iter();
    std::iter::from_fn(move || {
        loop {
            if let Some(path) = pending.next() {
                return Some(path);
            }
            let current = stack.pop()?;
            let Ok(mut entries) = fs.list(&current) else {
                continue;
            };
            entries.sort_by(|a, b| a.path.cmp(&b.path));
            let mut files = Vec::new();
            for entry in entries.into_iter().rev() {
                let name = entry
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_owned();
                if entry.is_dir {
                    if !skipped_dir(&name) {
                        stack.push(entry.path);
                    }
                } else if name.ends_with(".php") {
                    files.push(entry.path);
                }
            }
            files.reverse();
            pending = files.into_iter();
        }
    })
}

/// Egy lusta fájl-bejárás memoizált kezdete: az elemeket egyszer kéri le a bejárótól, és a további olvasók a már látott
/// elemeket IO nélkül kapják. Így egy kérésen belül több név / lekérdezés egyetlen bejáráson osztozik.
pub struct MemoWalk<'a> {
    state: RefCell<WalkState<'a>>,
}

struct WalkState<'a> {
    iter: Box<dyn Iterator<Item = PathBuf> + 'a>,
    seen: Vec<PathBuf>,
    done: bool,
}

impl<'a> MemoWalk<'a> {
    pub fn new(iter: impl Iterator<Item = PathBuf> + 'a) -> Self {
        Self {
            state: RefCell::new(WalkState {
                iter: Box::new(iter),
                seen: Vec::new(),
                done: false,
            }),
        }
    }

    /// Az `i`. elem (0-alapú); a bejárás csak addig halad, amíg szükséges.
    pub fn get(&self, i: usize) -> Option<PathBuf> {
        let mut state = self.state.borrow_mut();
        while state.seen.len() <= i && !state.done {
            match state.iter.next() {
                Some(path) => state.seen.push(path),
                None => state.done = true,
            }
        }
        state.seen.get(i).cloned()
    }

    /// Az elemek sorban (a már látottak IO nélkül, a többi lustán).
    pub fn iter(&self) -> impl Iterator<Item = PathBuf> + '_ {
        (0..).map_while(|i| self.get(i))
    }
}

/// A generátor környezete: projekt-gyökér, valamint a befecskendezett fájlrendszer és óra.
#[derive(Clone, Copy)]
pub struct Env<'a> {
    pub root: &'a Path,
    pub fs: &'a dyn FileSystem,
    pub clock: &'a dyn Clock,
}

#[cfg(test)]
mod atomic_tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("callgraph-atomic-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_existing_file_is_replaced_and_no_temp_file_is_left() {
        let dir = temp_dir("replace");
        let file = dir.join("a.txt");
        std::fs::write(&file, "old\n").unwrap();
        RealFs.write(&file, "new\n").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new\n");
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.txt"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_file_and_its_folders_are_created() {
        let dir = temp_dir("new");
        let file = dir.join("x/y/b.txt");
        RealFs.write(&file, "b").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "b");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn permissions_are_kept() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("perm");
        let file = dir.join("run.sh");
        std::fs::write(&file, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        RealFs.write(&file, "#!/bin/sh\necho hi\n").unwrap();
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_stays_a_link_and_its_target_changes() {
        let dir = temp_dir("link");
        let target = dir.join("real.txt");
        let link = dir.join("link.txt");
        std::fs::write(&target, "old").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        RealFs.write(&link, "new").unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
