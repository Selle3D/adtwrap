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
    let tmp = path.with_file_name(format!(
        ".{name}.{machine}-{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let written = std::fs::write(&tmp, bytes).and_then(|()| {
        // The file in place may be open in someone's reader for a moment. Access denied
        // is what replacing it gives then, as well as the sharing violations.
        let mut tries = 0;
        busy_retry(40, || match std::fs::rename(&tmp, path) {
            Err(e) if e.raw_os_error() == Some(5) && tries < 40 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(25));
                std::fs::rename(&tmp, path)
            }
            other => other,
        })
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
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
