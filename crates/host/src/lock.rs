//! One host per builds directory: an operating system lock on a file in
//! it, which the system releases when its process ends, even in a crash.
//! `pob history` takes it too while it writes, so nothing else writes a
//! build a host has open.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

/// The file locked, in the builds directory. Left there: only its lock
/// says a host is running.
pub const LOCK_FILE: &str = "host.lock";

/// A builds directory held; dropping it lets go
#[derive(Debug)]
pub struct BuildsLock {
    _file: Option<File>,
}

/// Why a builds directory can't be had
#[derive(Debug)]
pub enum Refused {
    /// Another host (or `pob history`) has it
    Taken(PathBuf),
    /// The lock file can't be made
    Io(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Taken(d) => write!(f, "a host is running already on {}", d.display()),
            Refused::Io(e) => f.write_str(e),
        }
    }
}

impl BuildsLock {
    /// Takes `builds` (a directory that exists) for this process. On a file
    /// system that has no locks it is had without one, with a warning.
    pub fn take(builds: &Path) -> Result<BuildsLock, Refused> {
        let path = builds.join(LOCK_FILE);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|e| Refused::Io(format!("{}: {e}", path.display())))?;
        match file.try_lock() {
            Ok(()) => Ok(BuildsLock { _file: Some(file) }),
            Err(TryLockError::WouldBlock) => Err(Refused::Taken(builds.to_path_buf())),
            Err(TryLockError::Error(e)) => {
                eprintln!(
                    "pob: {} can't be locked ({e}): start no second host on it",
                    path.display()
                );
                Ok(BuildsLock { _file: None })
            }
        }
    }

    /// Takes the builds directory the build in `dir` belongs to, for a
    /// command that writes the build itself: the user's builds are in it,
    /// the agents' two directories further down. `None` when `dir` is in no
    /// directory a host ever had.
    pub fn take_for(dir: &Path) -> Result<Option<BuildsLock>, Refused> {
        let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        // Through links, as the host may know it by another path; a
        // directory still to be made has none
        let dir = dir.canonicalize().unwrap_or(dir);
        match dir
            .ancestors()
            .skip(1)
            .take(3)
            .find(|a| a.join(LOCK_FILE).is_file())
        {
            Some(builds) => BuildsLock::take(builds).map(Some),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_at_a_time() {
        let root = std::env::temp_dir().join(format!("pob-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mine = root.join("RF");
        let agents = root.join("agents/claude/RF");
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::create_dir_all(&agents).unwrap();
        // No host ever ran here
        assert!(BuildsLock::take_for(&mine).unwrap().is_none());

        let held = BuildsLock::take(&root).unwrap();
        for again in [
            BuildsLock::take(&root).unwrap_err(),
            BuildsLock::take_for(&mine).unwrap_err(),
            BuildsLock::take_for(&agents).unwrap_err(),
        ] {
            assert!(matches!(again, Refused::Taken(_)), "{again}");
        }
        drop(held);
        // The file stays, and holds nothing up
        assert!(root.join(LOCK_FILE).is_file());
        let tool = BuildsLock::take_for(&agents).unwrap();
        assert!(tool.is_some());
        assert!(BuildsLock::take(&root).is_err());
        drop(tool);
        drop(BuildsLock::take(&root).unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }
}
