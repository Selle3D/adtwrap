//! `Project\.adtwrap.lock`: who has a package open, so two packagers on the same share
//! do not overwrite each other. It is advisory: another packager is warned and can open
//! the package read-only or take the lock over.
//!
//! A window that holds the lock checks it before every write and refreshes it while the
//! package stays open, so it notices when someone took the package over, and an open
//! package never looks abandoned to the others.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{Error, Result, io};

pub const FILE: &str = ".adtwrap.lock";

/// A lock older than this is considered abandoned (a crash, a machine that went away).
pub const STALE_HOURS: i64 = 12;

/// How often a window that holds a lock refreshes it.
pub const REFRESH: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockInfo {
    pub user: String,
    pub machine: String,
    /// RFC 3339 time the package was opened.
    pub since: String,
    /// Seconds since the Unix epoch, for the stale check: when the package was opened or
    /// the lock was last refreshed.
    pub since_epoch: i64,
    /// Which process holds it, so two windows of the same packager tell their locks
    /// apart. Empty in locks written by adtwrap 0.2 and earlier.
    #[serde(default)]
    pub token: String,
}

impl LockInfo {
    /// The same packager on the same machine, in whichever window.
    pub fn same_packager(&self, other: &LockInfo) -> bool {
        self.user.eq_ignore_ascii_case(&other.user)
            && self.machine.eq_ignore_ascii_case(&other.machine)
    }

    /// The same packager in the same process.
    pub fn is(&self, other: &LockInfo) -> bool {
        self.same_packager(other) && !self.token.is_empty() && self.token == other.token
    }
}

/// Tells this process's locks from those of the packager's other windows.
pub fn process_token() -> String {
    static TOKEN: OnceLock<String> = OnceLock::new();
    TOKEN
        .get_or_init(|| {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            format!("{}-{nanos:x}", std::process::id())
        })
        .clone()
}

pub fn path(project_dir: &Path) -> PathBuf {
    project_dir.join(FILE)
}

pub fn read(project_dir: &Path) -> Option<LockInfo> {
    read_checked(project_dir).ok().flatten()
}

/// Like [`read`], but a share that cannot be reached is an error rather than no lock. A
/// lock that does not parse is read once more, in case it was caught mid-write.
fn read_checked(project_dir: &Path) -> Result<Option<LockInfo>> {
    let p = path(project_dir);
    for attempt in 0..2 {
        let text = match std::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io(&p)(e)),
        };
        if let Ok(l) = serde_json::from_str(&text) {
            return Ok(Some(l));
        }
        if attempt == 0 {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    Ok(None)
}

/// Takes the lock for `me`. Fails with [`Error::Locked`] when someone else holds a lock
/// that is not stale; the caller decides whether to [`take_over`] or open read-only.
pub fn acquire(project_dir: &Path, me: &LockInfo) -> Result<()> {
    if let Some(held) = read(project_dir) {
        // The packager's own lock, from another window or a crash: that window finds
        // out on its next write.
        let mine = held.same_packager(me);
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

/// Checks that `me` still holds the lock: nobody took it over and it was not removed.
/// Fails with [`Error::LockLost`] otherwise, or with [`Error::Io`] when the share cannot
/// be reached.
pub fn verify(project_dir: &Path, me: &LockInfo) -> Result<LockInfo> {
    match read_checked(project_dir)? {
        Some(held) if held.is(me) => Ok(held),
        held => Err(Error::LockLost(held.map(Box::new))),
    }
}

/// [`verify`], then moves the stale check on to `me.since_epoch`, so a package that
/// stays open is never taken for abandoned. `since` keeps the time it was opened.
pub fn refresh(project_dir: &Path, me: &LockInfo) -> Result<()> {
    let mut held = verify(project_dir, me)?;
    held.since_epoch = me.since_epoch;
    take_over(project_dir, &held)
}

/// Releases the lock if it is ours; someone who took it over keeps it, and so does
/// another window of the same packager.
pub fn release(project_dir: &Path, me: &LockInfo) {
    if read(project_dir).is_some_and(|h| h.is(me)) {
        let _ = std::fs::remove_file(path(project_dir));
    }
}

/// The lock an operation that ends by itself (a command-line build) holds while it
/// writes; released when dropped.
#[derive(Debug)]
pub struct Hold {
    dir: PathBuf,
    me: LockInfo,
    taken: bool,
}

/// Holds the lock for `me` while an operation writes. The packager's own lock, from a
/// window they have open, is left as it is; anyone else's lock that is not stale fails
/// with [`Error::Locked`].
pub fn hold(project_dir: &Path, me: &LockInfo) -> Result<Hold> {
    let taken = !read_checked(project_dir)?.is_some_and(|h| h.same_packager(me));
    if taken {
        acquire(project_dir, me)?;
    }
    Ok(Hold {
        dir: project_dir.to_path_buf(),
        me: me.clone(),
        taken,
    })
}

impl Drop for Hold {
    fn drop(&mut self) {
        if self.taken {
            release(&self.dir, &self.me);
        }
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
            token: format!("{user}@{machine}").to_lowercase(),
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

    #[test]
    fn a_window_notices_it_was_taken_over() {
        let dir = tempfile::tempdir().unwrap();
        let a = who("A. Selle", "PKG-01", 1000);
        let b = who("J. Berg", "PKG-02", 2000);
        acquire(dir.path(), &a).unwrap();
        verify(dir.path(), &a).unwrap();
        take_over(dir.path(), &b).unwrap();
        match verify(dir.path(), &a) {
            Err(Error::LockLost(Some(by))) => assert_eq!(by.user, "J. Berg"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(refresh(dir.path(), &a), Err(Error::LockLost(_))));
        assert_eq!(
            read(dir.path()).unwrap(),
            b,
            "a lost lock is not written back"
        );
    }

    #[test]
    fn another_window_of_the_same_packager_takes_it_and_the_first_notices() {
        let dir = tempfile::tempdir().unwrap();
        let first = who("A. Selle", "PKG-01", 1000);
        let second = LockInfo {
            token: "second window".into(),
            ..who("a. selle", "pkg-01", 2000)
        };
        acquire(dir.path(), &first).unwrap();
        acquire(dir.path(), &second).unwrap();
        assert!(matches!(
            verify(dir.path(), &first),
            Err(Error::LockLost(Some(_)))
        ));
        release(dir.path(), &first);
        verify(dir.path(), &second).unwrap();
    }

    #[test]
    fn a_removed_lock_is_lost_not_taken_again() {
        let dir = tempfile::tempdir().unwrap();
        let a = who("A. Selle", "PKG-01", 1000);
        acquire(dir.path(), &a).unwrap();
        std::fs::remove_file(path(dir.path())).unwrap();
        assert!(matches!(
            refresh(dir.path(), &a),
            Err(Error::LockLost(None))
        ));
        assert!(read(dir.path()).is_none());
    }

    #[test]
    fn a_lock_from_before_tokens_is_no_windows() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            path(dir.path()),
            r#"{"user":"A. Selle","machine":"PKG-01","since":"t","since_epoch":1000}"#,
        )
        .unwrap();
        let old = read(dir.path()).unwrap();
        assert_eq!(old.token, "");
        assert!(!old.is(&old));
        assert!(verify(dir.path(), &who("A. Selle", "PKG-01", 0)).is_err());
    }

    #[test]
    fn refreshing_keeps_an_open_package_from_going_stale() {
        let dir = tempfile::tempdir().unwrap();
        let a = who("A. Selle", "PKG-01", 1000);
        acquire(dir.path(), &a).unwrap();
        let later = 1000 + STALE_HOURS * 3600;
        refresh(
            dir.path(),
            &LockInfo {
                since_epoch: later,
                ..a.clone()
            },
        )
        .unwrap();
        let held = read(dir.path()).unwrap();
        assert_eq!((held.since_epoch, held.since.as_str()), (later, "t1000"));
        // Twelve hours after the open, but not after the last refresh.
        match acquire(dir.path(), &who("J. Berg", "PKG-02", later + 60)) {
            Err(Error::Locked { by, .. }) => assert_eq!(by, "A. Selle"),
            other => panic!("{other:?}"),
        }
        acquire(
            dir.path(),
            &who("J. Berg", "PKG-02", later + STALE_HOURS * 3600 + 1),
        )
        .unwrap();
    }

    #[test]
    fn a_short_operation_holds_and_releases_but_leaves_the_packagers_window_alone() {
        let dir = tempfile::tempdir().unwrap();
        let cli = who("A. Selle", "PKG-01", 1000);
        {
            let _h = hold(dir.path(), &cli).unwrap();
            assert_eq!(read(dir.path()).unwrap(), cli);
        }
        assert!(read(dir.path()).is_none());

        let window = LockInfo {
            token: "window".into(),
            ..who("A. Selle", "PKG-01", 900)
        };
        acquire(dir.path(), &window).unwrap();
        drop(hold(dir.path(), &cli).unwrap());
        assert_eq!(read(dir.path()).unwrap(), window);

        assert!(matches!(
            hold(dir.path(), &who("J. Berg", "PKG-02", 1000)),
            Err(Error::Locked { .. })
        ));
    }
}
