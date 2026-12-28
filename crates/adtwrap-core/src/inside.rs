//! Reading and writing in a folder others can write to, such as a package on the company's
//! share, without being led out of it. A link (symbolic link or junction) put where a file or
//! folder is expected would otherwise be followed with the packager's rights: a file only
//! they may read is copied into the release, or one only they may change is written over.
//!
//! A path is looked at before it is used, and a file once more when it is open: where the
//! handle really leads must be below the root, so a folder swapped for a link in between is
//! found as well.

use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::path::{Path, PathBuf};

/// A folder, and what lies below it. The way to the root itself is the caller's and is
/// resolved as usual; nothing below it may be a link.
#[derive(Debug, Clone)]
pub struct Inside {
    root: PathBuf,
    /// Where the root really is; `None` on a volume that cannot say, where only the links
    /// on the path are looked for.
    real: Option<PathBuf>,
}

impl Inside {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.into(),
            real: std::fs::canonicalize(root).ok(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Refuses `path` when it is not below the root, or it or a folder on the way to it is a
    /// link. What is not there yet is no link.
    pub fn check(&self, path: &Path) -> Result<()> {
        let rel = path
            .strip_prefix(&self.root)
            .ok()
            .filter(|r| {
                r.components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
            })
            .ok_or_else(|| self.outside(path))?;
        let mut at = self.root.clone();
        for part in rel.components() {
            at.push(part);
            match std::fs::symlink_metadata(&at) {
                Ok(m) if m.file_type().is_symlink() => {
                    return Err(Error::other(format!(
                        "{} is a link; replace it with the file or folder itself",
                        at.display()
                    )));
                }
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => break,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn outside(&self, path: &Path) -> Error {
        Error::other(format!(
            "{} does not lie in {}",
            path.display(),
            self.root.display()
        ))
    }

    /// Whether the open `file`, reached as `path`, really lies below the root.
    fn verify(&self, file: &File, path: &Path) -> Result<()> {
        if let Some(real) = &self.real
            && !below(&real_path(file, path)?, real)
        {
            return Err(self.outside(path));
        }
        self.check(path)
    }

    /// Opens a file for reading.
    pub fn open(&self, path: &Path) -> Result<File> {
        self.check(path)?;
        let file = File::open(path)?;
        self.verify(&file, path)?;
        Ok(file)
    }

    /// Makes a new file; one that is there already is an error.
    pub fn create_new(&self, path: &Path) -> Result<File> {
        self.check(path)?;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        if let Err(e) = self.verify(&file, path) {
            drop(file);
            // It was made just now, wherever that was, and is empty.
            let _ = std::fs::remove_file(path);
            return Err(e);
        }
        Ok(file)
    }

    /// Makes a file, in place of one that is there.
    pub fn create(&self, path: &Path) -> Result<File> {
        self.check(path)?;
        match std::fs::remove_file(path) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        self.create_new(path)
    }

    /// Makes a folder and those on the way to it.
    pub fn create_dir_all(&self, path: &Path) -> Result<()> {
        self.check(path)?;
        std::fs::create_dir_all(path)?;
        self.check(path)
    }

    /// Removes a folder and what is in it, if it is there. Links in it are removed, not
    /// followed.
    pub fn remove_dir_all(&self, path: &Path) -> Result<()> {
        self.check(path)?;
        match std::fs::remove_dir_all(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    /// Writes a file whole or not at all, as [`crate::write_atomic`] does.
    pub fn write(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        self.check(path)?;
        crate::write::write_atomic_with(path, |tmp| self.create_new(tmp)?.write_all(bytes))
    }

    /// Copies `from`, which lies in `source`, to `to` in this folder, with its date.
    pub fn copy_from(&self, source: &Inside, from: &Path, to: &Path) -> Result<u64> {
        let mut src = source.open(from)?;
        self.write_from(&mut src, to, src_modified(from))
    }

    /// Copies a file the packager chose, from anywhere, to `to` in this folder.
    pub fn copy_in(&self, from: &Path, to: &Path) -> Result<u64> {
        let mut src = File::open(from)?;
        self.write_from(&mut src, to, src_modified(from))
    }

    fn write_from(
        &self,
        src: &mut dyn Read,
        to: &Path,
        modified: Option<std::time::SystemTime>,
    ) -> Result<u64> {
        let mut dest = self.create(to)?;
        let mut buf = vec![0; 1 << 20];
        let mut size = 0;
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            dest.write_all(&buf[..n])?;
            size += n as u64;
        }
        if let Some(t) = modified {
            // A share that keeps no such dates still has the file.
            let _ = dest.set_modified(t);
        }
        Ok(size)
    }
}

fn src_modified(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Whether `path` is `root` or below it, letter case aside.
fn below(path: &Path, root: &Path) -> bool {
    let mut path = path.components();
    root.components().all(|r| {
        path.next().is_some_and(|p| {
            p.as_os_str().to_string_lossy().to_lowercase()
                == r.as_os_str().to_string_lossy().to_lowercase()
        })
    })
}

/// Where an open file really is, asked of the handle and not of the path.
#[cfg(windows)]
#[allow(unsafe_code)]
fn real_path(file: &File, _: &Path) -> Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::{AsRawHandle, RawHandle};

    #[link(name = "kernel32", kind = "raw-dylib")]
    unsafe extern "system" {
        fn GetFinalPathNameByHandleW(file: RawHandle, path: *mut u16, len: u32, flags: u32) -> u32;
    }

    let mut buf = vec![0u16; 1024];
    loop {
        // SAFETY: the handle is open for as long as `file` is borrowed, and the buffer is as
        // long as the call is told.
        let n = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                buf.as_mut_ptr(),
                u32::try_from(buf.len()).expect("a short buffer"),
                0,
            )
        } as usize;
        match n {
            0 => return Err(Error::last_os_error()),
            n if n < buf.len() => {
                return Ok(std::ffi::OsString::from_wide(&buf[..n]).into());
            }
            n => buf.resize(n + 1, 0),
        }
    }
}

#[cfg(not(windows))]
fn real_path(_: &File, path: &Path) -> Result<PathBuf> {
    std::fs::canonicalize(path)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// A junction, which needs no privilege to make.
    fn junction(at: &Path, to: &Path) {
        let ok = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(at)
            .arg(to)
            .output()
            .unwrap();
        assert!(ok.status.success(), "{ok:?}");
    }

    #[test]
    fn nothing_is_read_or_written_through_a_junction() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, other) = (tmp.path().join("package"), tmp.path().join("other"));
        std::fs::create_dir_all(root.join("real")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("secret.txt"), "secret").unwrap();
        junction(&root.join("link"), &other);
        let inside = Inside::new(&root);

        let through = root.join("link").join("secret.txt");
        assert!(inside.open(&through).is_err());
        assert!(inside.create(&through).is_err());
        assert!(inside.write(&through, b"x").is_err());
        assert!(inside.create_dir_all(&root.join("link/new")).is_err());
        assert!(inside.remove_dir_all(&root.join("link")).is_err());
        assert_eq!(
            std::fs::read_to_string(other.join("secret.txt")).unwrap(),
            "secret"
        );
        assert_eq!(std::fs::read_dir(&other).unwrap().count(), 1);

        let to = root.join("real").join("a.txt");
        assert_eq!(inside.copy_in(&other.join("secret.txt"), &to).unwrap(), 6);
        inside.write(&to, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "new");
        assert!(inside.create_new(&to).is_err());
        assert!(inside.check(&root.join("..").join("other")).is_err());
    }

    /// The folder was real when it was looked at and a link when the file was opened: the
    /// handle tells.
    #[test]
    fn an_open_file_that_is_elsewhere_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, other) = (tmp.path().join("package"), tmp.path().join("other"));
        std::fs::create_dir_all(root.join("dir")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("a.txt"), "a").unwrap();
        std::fs::write(root.join("dir").join("a.txt"), "b").unwrap();
        let inside = Inside::new(&root);
        let file = File::open(other.join("a.txt")).unwrap();
        // The path is without links by now.
        let e = inside
            .verify(&file, &root.join("dir").join("a.txt"))
            .unwrap_err();
        assert!(e.to_string().contains("does not lie in"), "{e}");
    }
}
