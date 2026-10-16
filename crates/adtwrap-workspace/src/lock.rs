//! `Project\.adtwrap.lock`: who has a package open, so two packagers on the same share
//! do not overwrite each other. It is advisory: another packager is warned and can open
//! the package read-only or take the lock over.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Error, Result, io};

pub const FILE: &str = ".adtwrap.lock";

/// A lock older than this is considered abandoned (a crash, a machine that went away).
pub const STALE_HOURS: i64 = 12;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockInfo {
    pub user: String,
    pub machine: String,
    /// RFC 3339 time the package was opened.
    pub since: String,
    /// Seconds since the Unix epoch, for the stale check.
    pub since_epoch: i64,
}

pub fn path(project_dir: &Path) -> PathBuf {
    project_dir.join(FILE)
}

pub fn read(project_dir: &Path) -> Option<LockInfo> {
    serde_json::from_str(&std::fs::read_to_string(path(project_dir)).ok()?).ok()
}

/// Takes the lock for `me`. Fails with [`Error::Locked`] when someone else holds a lock
/// that is not stale; the caller decides whether to [`take_over`] or open read-only.
pub fn acquire(project_dir: &Path, me: &LockInfo) -> Result<()> {
    if let Some(held) = read(project_dir) {
        let mine = held.user.eq_ignore_ascii_case(&me.user)
            && held.machine.eq_ignore_ascii_case(&me.machine);
        let stale = me.since_epoch - held.since_epoch > STALE_HOURS * 3600;
        if !mine && !stale {
            return Err(Error::Locked {
                by: held.user,
                machine: held.machine,
                since: held.since,
            });
        }
    }
    take_over(project_dir, me)
}

pub fn take_over(project_dir: &Path, me: &LockInfo) -> Result<()> {
    let p = path(project_dir);
    std::fs::write(
        &p,
        serde_json::to_string_pretty(me).expect("lock serialises"),
    )
    .map_err(io(&p))
}

/// Releases the lock if it is ours; someone who took it over keeps it.
pub fn release(project_dir: &Path, me: &LockInfo) {
    if read(project_dir).is_some_and(|h| {
        h.user.eq_ignore_ascii_case(&me.user) && h.machine.eq_ignore_ascii_case(&me.machine)
    }) {
        let _ = std::fs::remove_file(path(project_dir));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(user: &str, machine: &str, at: i64) -> LockInfo {
        LockInfo {
            user: user.into(),
            machine: machine.into(),
            since: format!("t{at}"),
            since_epoch: at,
        }
    }

    #[test]
    fn second_packager_is_refused_until_stale() {
        let dir = tempfile::tempdir().unwrap();
        acquire(dir.path(), &who("A. Selle", "PKG-01", 1000)).unwrap();
        acquire(dir.path(), &who("A. Selle", "PKG-01", 2000)).unwrap();
        match acquire(dir.path(), &who("J. Berg", "PKG-02", 3000)) {
            Err(Error::Locked { by, machine, .. }) => {
                assert_eq!((by.as_str(), machine.as_str()), ("A. Selle", "PKG-01"))
            }
            other => panic!("{other:?}"),
        }
        acquire(
            dir.path(),
            &who("J. Berg", "PKG-02", 2000 + STALE_HOURS * 3600 + 1),
        )
        .unwrap();
        release(dir.path(), &who("A. Selle", "PKG-01", 0));
        assert_eq!(
            read(dir.path()).unwrap().user,
            "J. Berg",
            "the old holder cannot release a lock it lost"
        );
        release(dir.path(), &who("j. berg", "pkg-02", 0));
        assert!(read(dir.path()).is_none());
    }
}
