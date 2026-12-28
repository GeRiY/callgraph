//! A `git` parancs egyetlen belépési pontja (az `impact` diffje és a `cochange` bányásza közös): a környezet
//! (`GIT_OPTIONAL_LOCKS=0`: olvasás közben ne írjon az indexbe) és a hibák értelmezése egy helyen van.

use std::path::Path;
use std::process::Command;

/// Miért nem futott le a git.
#[derive(Debug)]
pub enum GitError {
    /// A `git` nincs a PATH-on.
    NotFound,
    /// Máshogy nem indítható (az OS hibaüzenete).
    Spawn(String),
    /// Lefutott, de hibával: a stderr első nem üres sora (a `fatal: ` nélkül).
    Failed(String),
}

/// A git parancs a `root` mappában, a közös környezettel.
pub fn command(root: &Path) -> Command {
    let mut command = Command::new("git");
    command.current_dir(root).env("GIT_OPTIONAL_LOCKS", "0");
    command
}

/// A git kimenete (stdout), ha a parancs sikerrel zárult.
pub fn output(root: &Path, args: &[&str]) -> Result<Vec<u8>, GitError> {
    let output = command(root).args(args).output().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            GitError::NotFound
        } else {
            GitError::Spawn(error.to_string())
        }
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let first = stderr
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("")
            .trim();
        let first = first.strip_prefix("fatal: ").unwrap_or(first);
        return Err(GitError::Failed(first.to_owned()));
    }
    Ok(output.stdout)
}
