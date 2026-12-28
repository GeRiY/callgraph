//! Command minta: minden fájlt módosító lépés egy parancs-objektum (`WriteNew`, `InsertInto`, `ReplaceRange`,
//! `Undo`), egységes `execute` felülettel. Az új szöveget a `Generator` már elkészítette és ellenőrizte; a parancs
//! csak írja. Minden meglévő fájlt érintő parancs előtt mentés készül (`Backups`, Memento), így az `Undo` is
//! egységesen működik — az `undo` többlépéses verem: minden írás egy mentést tesz rá, minden `undo` egyet vesz le (nincs ide-oda kapcsolás).

use std::io::ErrorKind;

use super::backup::{Backups, Journal, JournalEntry};
use super::error::{GenError, GenResult, Kind};
use super::fs::Env;

/// Egy végrehajtható szerkesztés.
pub trait EditCommand {
    /// Elvégzi az írást; az egysoros jelentést adja vissza (mi hova került, melyik mentés készült).
    fn execute(&self, env: Env<'_>) -> GenResult<String>;
}

fn backup_note(backup: Option<&str>) -> String {
    match backup {
        Some(path) => crate::tf!("backup: {}", "mentés: {}", path),
        None => crate::t!("backup: none", "mentés: nincs").to_owned(),
    }
}

fn protected(rel: &str) -> GenError {
    GenError::new(crate::tf!(
        "{} is protected by .callgraphignore (`protect`), not modifying it",
        "{} védett a .callgraphignore-ban (`protect`), nem módosítom",
        rel
    ))
    .with_kind(Kind::Protected)
}

/// Meglévő (vagy új) fájl írása: előbb a mentés, utána az írás. A mentés útját adja vissza.
fn commit(env: Env<'_>, rel: &str, text: &str) -> GenResult<Option<String>> {
    let path = env.root.join(rel);
    if env.fs.is_protected(&path) {
        return Err(protected(rel));
    }
    let backup = if env.fs.exists(&path) {
        let old = env.fs.read(&path).map_err(|e| {
            GenError::new(crate::tf!(
                "cannot read {}: {}",
                "nem olvasható: {}: {}",
                rel,
                e
            ))
        })?;
        Some(Backups::new(env).save(rel, &old)?)
    } else {
        None
    };
    env.fs.write(&path, text).map_err(|e| {
        GenError::new(crate::tf!(
            "cannot write {}: {}",
            "nem írható: {}: {}",
            rel,
            e
        ))
    })?;
    Ok(backup)
}

/// Új fájl létrehozása; létezőt soha nem ír felül.
pub struct WriteNew {
    pub rel: String,
    pub text: String,
}

impl EditCommand for WriteNew {
    fn execute(&self, env: Env<'_>) -> GenResult<String> {
        let path = env.root.join(&self.rel);
        if env.fs.is_protected(&path) {
            return Err(protected(&self.rel));
        }
        env.fs.create_new(&path, &self.text).map_err(|e| {
            if e.kind() == ErrorKind::AlreadyExists {
                GenError::new(crate::tf!(
                    "{} already exists — to change it use --into <file>::Class or --replace <file>::method",
                    "{} már létezik — módosításhoz használd: --into <fájl>::Osztály vagy --replace <fájl>::metódus",
                    self.rel
                ))
                .with_kind(Kind::Exists)
            } else {
                GenError::new(crate::tf!(
                    "cannot write {}: {}",
                    "nem írható: {}: {}",
                    self.rel,
                    e
                ))
            }
        })?;
        // a létrehozás naplója: az `undo` (fájl nélkül és `undo <fájl>`) ebből törli az új fájlt; ha a napló nem
        // írható, a létrehozás attól még sikeres
        let _ = Backups::new(env).write_journal(&[JournalEntry {
            rel: self.rel.clone(),
            backup: None,
        }]);
        let lines = self.text.lines().count();
        Ok(crate::tf!(
            "wrote {} ({} lines) · {}",
            "írtam: {} ({} sor) · {}",
            self.rel,
            lines,
            backup_note(None)
        ))
    }
}

/// Tagok beszúrása egy meglévő osztályba (a teljes új szöveggel, a leíró jelentés-előtaggal).
pub struct InsertInto {
    pub rel: String,
    pub text: String,
    pub summary: String,
}

impl EditCommand for InsertInto {
    fn execute(&self, env: Env<'_>) -> GenResult<String> {
        let backup = commit(env, &self.rel, &self.text)?;
        Ok(format!(
            "{} · {}",
            self.summary,
            backup_note(backup.as_deref())
        ))
    }
}

/// Sortartomány / metódus cseréje (a teljes új szöveggel, a leíró jelentés-előtaggal).
pub struct ReplaceRange {
    pub rel: String,
    pub text: String,
    pub summary: String,
}

impl EditCommand for ReplaceRange {
    fn execute(&self, env: Env<'_>) -> GenResult<String> {
        let backup = commit(env, &self.rel, &self.text)?;
        Ok(format!(
            "{} · {}",
            self.summary,
            backup_note(backup.as_deref())
        ))
    }
}

/// Egy fájl a csoportos íráshoz: a teljes új szöveggel (a fájl lehet új vagy meglévő).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupFile {
    pub rel: String,
    pub text: String,
}

/// Több fájl egy tranzakcióban (preset): mindegyik előtt mentés, az írás után egy napló, amelyből egyetlen `undo`
/// az összes fájlt visszaállítja. Ha egy fájl írása hibázik, az addig írtak visszaállnak.
pub struct WriteGroup {
    pub files: Vec<GroupFile>,
}

impl WriteGroup {
    /// Kiírja a fájlokat; a visszaadott sorok a fájlok sorrendjében: `(fájl, mentés-útja)` (`None`: új fájl).
    pub fn execute_all(&self, env: Env<'_>) -> GenResult<Vec<JournalEntry>> {
        self.execute_with_removals(env, &[])
    }

    /// Mint az `execute_all`, és a fájlok kiírása után törli a `removals` fájlokat is (fájl-áthelyezés: az új
    /// helyre írás + a régi törlése). A törölt fájl tartalma előbb mentésre kerül, és a naplóba `edit` sorként
    /// kerül, így az `undo` visszaállítja; az új helyen létrehozott fájlt törli.
    pub fn execute_with_removals(
        &self,
        env: Env<'_>,
        removals: &[String],
    ) -> GenResult<Vec<JournalEntry>> {
        for rel in self.files.iter().map(|f| &f.rel).chain(removals) {
            if env.fs.is_protected(&env.root.join(rel)) {
                return Err(protected(rel));
            }
        }
        let mut done: Vec<JournalEntry> = Vec::new();
        for file in &self.files {
            match write_one(env, file) {
                Ok(entry) => done.push(entry),
                Err(e) => {
                    rollback(env, &done);
                    return Err(e);
                }
            }
        }
        for rel in removals {
            match remove_one(env, rel) {
                Ok(entry) => done.push(entry),
                Err(e) => {
                    rollback(env, &done);
                    return Err(e);
                }
            }
        }
        if let Err(e) = Backups::new(env).write_journal(&done) {
            rollback(env, &done);
            return Err(e);
        }
        Ok(done)
    }
}

/// Egy fájl írása: meglévőnél mentéssel, újnál `create_new`-val.
fn write_one(env: Env<'_>, file: &GroupFile) -> GenResult<JournalEntry> {
    let path = env.root.join(&file.rel);
    if env.fs.exists(&path) {
        let backup = commit(env, &file.rel, &file.text)?;
        return Ok(JournalEntry {
            rel: file.rel.clone(),
            backup,
        });
    }
    env.fs.create_new(&path, &file.text).map_err(|e| {
        GenError::new(crate::tf!(
            "cannot write {}: {}",
            "nem írható: {}: {}",
            file.rel,
            e
        ))
    })?;
    Ok(JournalEntry {
        rel: file.rel.clone(),
        backup: None,
    })
}

/// Egy meglévő fájl törlése mentéssel (a naplóban `edit`: az `undo` visszaírja).
fn remove_one(env: Env<'_>, rel: &str) -> GenResult<JournalEntry> {
    let path = env.root.join(rel);
    let old = env.fs.read(&path).map_err(|e| {
        GenError::new(crate::tf!(
            "cannot read {}: {}",
            "nem olvasható: {}: {}",
            rel,
            e
        ))
    })?;
    let backup = Backups::new(env).save(rel, &old)?;
    env.fs.remove(&path).map_err(|e| {
        GenError::new(crate::tf!(
            "cannot remove {}: {}",
            "nem törölhető: {}: {}",
            rel,
            e
        ))
    })?;
    Ok(JournalEntry {
        rel: rel.to_owned(),
        backup: Some(backup),
    })
}

/// A már kiírt fájlok visszaállítása hiba után (fordított sorrendben; a hibákat nem jelentjük, a mentések
/// megmaradnak).
fn rollback(env: Env<'_>, done: &[JournalEntry]) {
    for entry in done.iter().rev() {
        let path = env.root.join(&entry.rel);
        match &entry.backup {
            Some(backup) => {
                if let Ok(old) = env.fs.read(&env.root.join(backup)) {
                    let _ = env.fs.write(&path, &old);
                }
            }
            None => {
                let _ = env.fs.remove(&path);
            }
        }
    }
}

/// Visszaállítás: a fájl tartalmának visszaírása mentés készítése nélkül (az `undo` verem: kivétel, nem újabb
/// írás, ezért nem lesz belőle ide-oda kapcsolgatás).
fn restore(env: Env<'_>, rel: &str, content: &str) -> GenResult<()> {
    let path = env.root.join(rel);
    if env.fs.is_protected(&path) {
        return Err(protected(rel));
    }
    env.fs.write(&path, content).map_err(|e| {
        GenError::new(crate::tf!(
            "cannot write {}: {}",
            "nem írható: {}: {}",
            rel,
            e
        ))
    })
}

/// A csoportos írás visszavonása egy lépésben: a mentésből visszaállított fájlok és a törölt új fájlok sorai.
fn undo_group(env: Env<'_>, backups: &Backups<'_>, journal: &Journal) -> GenResult<String> {
    // előbb minden mentés beolvasása: ha bármelyik hiányzik, semmi nem változik
    let mut plan: Vec<(&JournalEntry, Option<String>)> = Vec::new();
    for entry in &journal.entries {
        let content = match &entry.backup {
            Some(backup) => Some(env.fs.read(&env.root.join(backup)).map_err(|e| {
                GenError::new(crate::tf!(
                    "cannot read the backup {}: {}",
                    "a mentés nem olvasható: {}: {}",
                    backup,
                    e
                ))
            })?),
            None => None,
        };
        plan.push((entry, content));
    }
    let mut lines = Vec::new();
    for (entry, content) in plan {
        match (&entry.backup, content) {
            (Some(backup), Some(old)) => {
                restore(env, &entry.rel, &old)?;
                // a visszaállított mentés elfogyott: az `undo` verem, a következő lépés a régebbi állapot
                let _ = env.fs.remove(&env.root.join(backup));
                lines.push(crate::tf!(
                    "restored {} from {}",
                    "visszaállítva: {} ← {}",
                    entry.rel,
                    backup
                ));
            }
            _ => {
                let path = env.root.join(&entry.rel);
                if env.fs.is_protected(&path) {
                    return Err(protected(&entry.rel));
                }
                env.fs.remove(&path).map_err(|e| {
                    GenError::new(crate::tf!(
                        "cannot remove {}: {}",
                        "nem törölhető: {}: {}",
                        entry.rel,
                        e
                    ))
                })?;
                lines.push(crate::tf!(
                    "removed {} (created by the last generate)",
                    "törölve: {} (az utolsó generálás hozta létre)",
                    entry.rel
                ));
            }
        }
    }
    backups.clear_journal();
    Ok(lines.join("\n"))
}
/// Egy újonnan létrehozott fájl visszavonása: a fájl törlése, és kikerül a napló sorai közül (a többi sor marad).
fn undo_created(
    env: Env<'_>,
    backups: &Backups<'_>,
    journal: &Journal,
    rel: &str,
) -> GenResult<String> {
    let path = env.root.join(rel);
    if env.fs.is_protected(&path) {
        return Err(protected(rel));
    }
    env.fs.remove(&path).map_err(|e| {
        GenError::new(crate::tf!(
            "cannot remove {}: {}",
            "nem törölhető: {}: {}",
            rel,
            e
        ))
    })?;
    let rest: Vec<JournalEntry> = journal
        .entries
        .iter()
        .filter(|e| e.rel != rel)
        .cloned()
        .collect();
    if rest.is_empty() {
        backups.clear_journal();
    } else {
        backups.write_journal(&rest)?;
    }
    Ok(crate::tf!(
        "removed {} (created by the last generate)",
        "törölve: {} (az utolsó generálás hozta létre)",
        rel
    ))
}

/// A fájl legutóbbi mentésének visszaállítása és elfogyasztása (fájl nélkül: a legutóbb mentetté; ha az utolsó művelet egy preset
/// volt, annak összes fájlja egy lépésben).
pub struct Undo {
    pub rel: Option<String>,
}

impl EditCommand for Undo {
    fn execute(&self, env: Env<'_>) -> GenResult<String> {
        let backups = Backups::new(env);
        if self.rel.is_none()
            && let Some(journal) = backups.current_journal()
        {
            return undo_group(env, &backups, &journal);
        }
        // egy ÉPPEN létrehozott fájl (nincs mentése, de az utolsó írás naplója szerint új): az `undo <fájl>` törli
        if let Some(rel) = &self.rel
            && backups.newest(rel).is_none()
            && let Some(journal) = backups.current_journal()
            && journal
                .entries
                .iter()
                .any(|e| e.rel == *rel && e.backup.is_none())
        {
            return undo_created(env, &backups, &journal, rel);
        }
        let found = match &self.rel {
            Some(rel) => backups.newest(rel).map(|path| (rel.clone(), path)),
            None => backups.newest_overall(),
        };
        let Some((rel, source)) = found else {
            return Err(GenError::new(match &self.rel {
                Some(rel) => crate::tf!(
                    "no backup of {} (backups: .callgraph/backups/)",
                    "nincs mentés ehhez: {} (a mentések: .callgraph/backups/)",
                    rel
                ),
                None => crate::t!(
                    "no backups yet (backups: .callgraph/backups/)",
                    "még nincs mentés (a mentések: .callgraph/backups/)"
                )
                .to_owned(),
            }));
        };
        let content = env.fs.read(&source).map_err(|e| {
            GenError::new(crate::tf!(
                "cannot read the backup {}: {}",
                "a mentés nem olvasható: {}: {}",
                source.display(),
                e
            ))
        })?;
        restore(env, &rel, &content)?;
        let from = super::project::relative(env.root, &source)
            .unwrap_or_else(|| source.display().to_string());
        // verem: a felhasznált mentés kikerül, a következő `undo` a régebbi állapotot hozza vissza
        let _ = env.fs.remove(&source);
        let left = backups.list(&rel).len();
        Ok(crate::tf!(
            "restored {} from {} · {} older step(s) left",
            "visszaállítva: {} ← {} · {} régebbi lépés maradt",
            rel,
            from,
            left
        ))
    }
}
