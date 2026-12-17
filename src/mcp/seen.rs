//! A munkamenetben látott fájl-verziók: az MCP-szerver megjegyzi, melyik verzióját mutatta egy fájlnak (`outline`,
//! `method_body` …), és a `modify` sorszámos szerkesztéseihez automatikusan hozzáteszi (`fájl@rev`). Így ha a fájl
//! közben megváltozott (az agent más eszközzel írta, formázó futott, másik munkamenet), a régi sorszámokkal nem ír
//! rossz helyre — és ehhez az agentnek nem kell egy tokent sem a verzióra költenie. Metódus-címre és `s///`-re (amely
//! a tartalmat ellenőrzi) nem kell: azok az elcsúszott fájlban is jó helyre mutatnak.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::params::ModifyParams;

#[derive(Debug, Default)]
pub(crate) struct Seen {
    revs: Mutex<HashMap<PathBuf, String>>,
}

/// A fájl mostani verziója (a `modify` verziójával azonos: a tartalom sha256-jának első 4 hex jegye).
fn current_rev(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(crate::modify::guard::revision(&text))
}

/// Sorszámos (`@@ 42 …`, `@@ 42-45 …`) cím van-e a szerkesztésben.
fn uses_line_numbers(edits: &str) -> bool {
    edits.lines().any(|line| {
        line.strip_prefix("@@")
            .map(str::trim_start)
            .is_some_and(|rest| {
                rest.starts_with(|c: char| c.is_ascii_digit()) && !rest.starts_with("0 ")
            })
    })
}

impl Seen {
    /// Egy megmutatott fájl verziója (mappára / nem létező fájlra semmi).
    pub(crate) fn record(&self, file: &Path) {
        if !file.is_file() {
            return;
        }
        if let (Some(rev), Ok(mut revs)) = (current_rev(file), self.revs.lock()) {
            revs.insert(file.to_path_buf(), rev);
        }
    }

    /// Minden megjegyzett verzió elfelejtése (a `generate` / `rename` / `undo` más fájlokat is írhat).
    pub(crate) fn clear(&self) {
        if let Ok(mut revs) = self.revs.lock() {
            revs.clear();
        }
    }

    fn rev_of(&self, root: &Path, rel: &str) -> Option<String> {
        self.revs.lock().ok()?.get(&root.join(rel)).cloned()
    }

    /// A `modify` paraméterei a látott verziókkal: csak sorszámos szerkesztésnél, és csak ahol az agent nem adott
    /// meg verziót (`fájl@rev`) — a parancssori fájlnál és az `@@ file` fejléceknél is.
    pub(crate) fn stamp(&self, root: &Path, params: &ModifyParams) -> ModifyParams {
        let mut out = params.clone();
        if !uses_line_numbers(&params.edits) {
            return out;
        }
        let with_rev = |spec: &str| -> Option<String> {
            let (path, rev) = crate::modify::dsl::split_rev(spec);
            if rev.is_some() {
                return None;
            }
            self.rev_of(root, &path).map(|rev| format!("{path}@{rev}"))
        };
        if let Some(stamped) = params.file.as_deref().and_then(with_rev) {
            out.file = Some(stamped);
        }
        out.edits = params
            .edits
            .split('\n')
            .map(|line| {
                let body = line.strip_suffix('\r').unwrap_or(line);
                match body
                    .strip_prefix("@@")
                    .map(str::trim)
                    .and_then(|r| r.strip_prefix("file "))
                {
                    Some(spec) => match with_rev(spec.trim()) {
                        Some(stamped) => format!("@@ file {stamped}"),
                        None => line.to_owned(),
                    },
                    None => line.to_owned(),
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        out
    }

    /// Egy sikeres `modify` után a fájlok új verziója a válasz fejléceiből (`modified app/Pay.php@d4af · …`) — a
    /// következő szerkesztés a válaszban látott új sorszámokkal dolgozik.
    pub(crate) fn after_modify(&self, root: &Path, answer: &str) {
        let Ok(mut revs) = self.revs.lock() else {
            return;
        };
        // csak a valódi írás fejlécei (a próba — `would modify` — verziója nem a lemezen lévő fájlé)
        let written = [
            crate::i18n::tr("modified ", "módosítva "),
            "modified ",
            "módosítva ",
        ];
        for line in answer.lines() {
            let Some(head) = written.iter().find_map(|w| line.strip_prefix(w)) else {
                continue;
            };
            let Some(spec) = head.split(" · ").next().map(str::trim) else {
                continue;
            };
            if let (path, Some(rev)) = crate::modify::dsl::split_rev(spec)
                && root.join(&path).is_file()
            {
                revs.insert(root.join(path), rev);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("callgraph-seen-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("app")).unwrap();
        std::fs::write(dir.join("app/a.php"), "<?php\n$a = 1;\n").unwrap();
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        dir
    }

    fn params(file: Option<&str>, edits: &str) -> ModifyParams {
        ModifyParams {
            file: file.map(str::to_owned),
            edits: edits.to_owned(),
            ..ModifyParams::default()
        }
    }

    #[test]
    fn a_seen_file_gets_its_version_for_line_edits_only() {
        let root = project("stamp");
        let seen = Seen::default();
        seen.record(&root.join("app/a.php"));
        let rev = current_rev(&root.join("app/a.php")).unwrap();
        let stamped = seen.stamp(&root, &params(Some("app/a.php"), "@@ 2 = $a = 2;"));
        assert_eq!(
            stamped.file.as_deref(),
            Some(format!("app/a.php@{rev}").as_str())
        );
        // metódus-cím / s///: nincs verzió (az elcsúszott fájlban is jó helyre mutat)
        let method = seen.stamp(&root, &params(Some("app/a.php"), "@@ run{} = x();"));
        assert_eq!(method.file.as_deref(), Some("app/a.php"));
        // `0` (a fájl eleje) sem sorszám-függő
        let start = seen.stamp(&root, &params(Some("app/a.php"), "@@ 0 > x"));
        assert_eq!(start.file.as_deref(), Some("app/a.php"));
        // az agent saját verziója megmarad; a nem látott fájl változatlan
        let own = seen.stamp(&root, &params(Some("app/a.php@beef"), "@@ 2 -"));
        assert_eq!(own.file.as_deref(), Some("app/a.php@beef"));
        let unseen = seen.stamp(&root, &params(Some("b.txt"), "@@ 1 -"));
        assert_eq!(unseen.file.as_deref(), Some("b.txt"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn file_headers_in_the_edits_are_stamped_too() {
        let root = project("headers");
        let seen = Seen::default();
        seen.record(&root.join("b.txt"));
        let rev = current_rev(&root.join("b.txt")).unwrap();
        let stamped = seen.stamp(
            &root,
            &params(None, "@@ file b.txt\n@@ 1 = B\n@@ file app/a.php\n@@ 2 -"),
        );
        assert_eq!(
            stamped.edits,
            format!("@@ file b.txt@{rev}\n@@ 1 = B\n@@ file app/a.php\n@@ 2 -")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_answer_of_a_modify_updates_the_versions_and_clear_forgets_them() {
        let root = project("after");
        let seen = Seen::default();
        seen.after_modify(&root, "modified app/a.php@1a2b · 1 edits · syntax ok\nL2 =1\n  2|$a = 2;\nundo: callgraph undo");
        let stamped = seen.stamp(&root, &params(Some("app/a.php"), "@@ 2 -"));
        assert_eq!(stamped.file.as_deref(), Some("app/a.php@1a2b"));
        seen.clear();
        let cleared = seen.stamp(&root, &params(Some("app/a.php"), "@@ 2 -"));
        assert_eq!(cleared.file.as_deref(), Some("app/a.php"));
        // a próba (`would modify`) nem írt: a verziója nem kerül be
        seen.after_modify(
            &root,
            "would modify app/a.php@9999 · 1 edits\ndry run: nothing written",
        );
        assert_eq!(
            seen.stamp(&root, &params(Some("app/a.php"), "@@ 2 -"))
                .file
                .as_deref(),
            Some("app/a.php")
        );
        // mappa: nincs verzió
        seen.record(&root.join("app"));
        assert!(seen.revs.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
