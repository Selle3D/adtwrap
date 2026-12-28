//! Writing a file that others read and write at the same time, on a share.

use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

/// Runs `f` again while another process has the file open in a way that is in ours, for
/// up to about `tries` × 25 ms.
pub fn busy_retry<T>(tries: u32, mut f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    // ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION.
    let busy = |e: &std::io::Error| matches!(e.raw_os_error(), Some(32 | 33));
    for _ in 0..tries {
        match f() {
            Err(e) if busy(&e) => std::thread::sleep(Duration::from_millis(25)),
            other => return other,
        }
    }
    f()
}

/// Writes `bytes` to `path` so that nobody reading it sees half a file or an empty one:
/// to a file of its own next to it, which then takes its place. Two writers at the same
/// moment leave the whole file of one of them, never a mix. The folder must exist.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    write_atomic_with(path, |tmp| {
        // Never a file, or a link, that is there already.
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(tmp)?
            .write_all(bytes)
    })
}

/// [`write_atomic`], with `write` making and filling the file next to `path`, which is a new
/// one.
pub(crate) fn write_atomic_with(
    path: &Path,
    write: impl FnOnce(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("not a file path"))?
        .to_string_lossy();
    // Several computers write to the same folder: the process id alone is not unique.
    let machine: String = std::env::var("COMPUTERNAME")
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    // The time as well, so that a file left by a run that was stopped is not met again.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp = path.with_file_name(format!(
        ".{name}.{machine}-{}-{now:x}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let written = write(&tmp).and_then(|()| replace(&tmp, path));
    if matches!(&written, Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists) {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// Moves `tmp` into the place of `path`, waiting while the file in place is in use. On a
/// share, replacing a file someone is reading or replacing at that moment is refused with
/// access denied (5) rather than a sharing violation, so that counts as in use here too:
/// the folder was just written to, so it is not a matter of permissions. The wait is a few
/// seconds at most, and uneven, so that two writers do not keep meeting.
fn replace(tmp: &Path, path: &Path) -> std::io::Result<()> {
    let in_use = |e: &std::io::Error| matches!(e.raw_os_error(), Some(5 | 32 | 33));
    for attempt in 0..120_u64 {
        match std::fs::rename(tmp, path) {
            Err(e) if in_use(&e) => {
                let uneven = u64::from(std::process::id()).wrapping_add(attempt * 7) % 20;
                std::thread::sleep(Duration::from_millis(10 + uneven));
            }
            other => return other,
        }
    }
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_never_sees_half_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared.txt");
        let (short, long) = ("a".repeat(10), "b".repeat(200_000));
        write_atomic(&path, short.as_bytes()).unwrap();
        std::thread::scope(|s| {
            for text in [&short, &long] {
                let path = &path;
                s.spawn(move || {
                    for _ in 0..40 {
                        write_atomic(path, text.as_bytes()).unwrap();
                    }
                });
            }
            let path = &path;
            let (short, long) = (&short, &long);
            s.spawn(move || {
                for _ in 0..400 {
                    if let Ok(read) = std::fs::read_to_string(path) {
                        assert!(read == *short || read == *long, "{} bytes", read.len());
                    }
                }
            });
        });
        // Nothing of the writing is left next to it.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
