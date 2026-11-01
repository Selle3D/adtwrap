//! Opening a file in a folder the sandbox can write to, without following anything it put
//! there. The sandbox may still run while the host reads its output and every use of a path
//! resolves it again, so a check of the path says nothing about the next open, and opening a
//! link to a share has already connected to that server. Here the folder is opened once, the
//! file is opened from that handle, and what is checked is what is read. Win32 cannot open a
//! file relative to a handle; `NtOpenFile` can.

use std::ffi::c_void;
use std::fs::{File, Metadata, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, RawHandle};
use std::path::Path;

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_GENERIC_READ: u32 = 0x0012_0089;
/// Read, write and delete, as `File::open` shares a file.
const FILE_SHARE_ALL: u32 = 0x0000_0007;
const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x0000_0020;
const FILE_NON_DIRECTORY_FILE: u32 = 0x0000_0040;
const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const OBJ_CASE_INSENSITIVE: u32 = 0x0000_0040;
const OBJ_DONT_REPARSE: u32 = 0x0000_1000;

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *const u16,
}

#[repr(C)]
struct ObjectAttributes {
    length: u32,
    root_directory: RawHandle,
    object_name: *const UnicodeString,
    attributes: u32,
    security_descriptor: *const c_void,
    security_quality_of_service: *const c_void,
}

#[repr(C)]
struct IoStatusBlock {
    status: usize,
    information: usize,
}

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtOpenFile(
        handle: *mut RawHandle,
        access: u32,
        attributes: *const ObjectAttributes,
        status: *mut IoStatusBlock,
        share: u32,
        options: u32,
    ) -> i32;
}

/// Opens the file `name` (one name, not a path) in the folder `dir` for reading. `None` unless
/// `dir` is a real folder and `name` a real file in it: a link, a junction or any other
/// reparse point in either place is not followed, not even to see where it leads. What leads
/// to `dir` is resolved as usual, so that has to be out of the sandbox's reach.
pub fn open(dir: &Path, name: &str) -> Option<File> {
    open_in(&open_dir(dir)?, name)
}

/// What the handle stands for, unless that is a reparse point.
fn not_reparse(file: &File) -> Option<Metadata> {
    let meta = file.metadata().ok()?;
    (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0).then_some(meta)
}

fn open_dir(path: &Path) -> Option<File> {
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    not_reparse(&dir)?.is_dir().then_some(dir)
}

fn open_in(dir: &File, name: &str) -> Option<File> {
    let wide: Vec<u16> = name.encode_utf16().collect();
    let bytes = u16::try_from(wide.len() * 2).ok()?;
    let object_name = UnicodeString {
        length: bytes,
        maximum_length: bytes,
        buffer: wide.as_ptr(),
    };
    let attributes = ObjectAttributes {
        length: size_of::<ObjectAttributes>() as u32,
        root_directory: dir.as_raw_handle(),
        object_name: &object_name,
        attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        security_descriptor: std::ptr::null(),
        security_quality_of_service: std::ptr::null(),
    };
    let mut handle: RawHandle = std::ptr::null_mut();
    let mut status = IoStatusBlock {
        status: 0,
        information: 0,
    };
    // SAFETY: every pointer points at a local that outlives the call, and `dir` keeps the
    // root handle open for it.
    let result = unsafe {
        NtOpenFile(
            &mut handle,
            FILE_GENERIC_READ,
            &attributes,
            &mut status,
            FILE_SHARE_ALL,
            FILE_SYNCHRONOUS_IO_NONALERT | FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT,
        )
    };
    if result < 0 {
        return None;
    }
    // SAFETY: the call succeeded, so `handle` is a new synchronous handle nothing else owns.
    let file = unsafe { File::from_raw_handle(handle) };
    not_reparse(&file)?.is_file().then_some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::io::Read;
    use std::path::PathBuf;
    use std::process::Command;

    const NAME: &str = "screenshot-1.png";

    fn junction(link: &Path, target: &Path) {
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }

    fn text(mut file: File) -> String {
        let mut s = String::new();
        file.read_to_string(&mut s).unwrap();
        s
    }

    /// A folder with the sandbox's file and a folder with a file of the host's by that name.
    fn folders(tmp: &Path) -> (PathBuf, PathBuf) {
        let (out, host) = (tmp.join("out"), tmp.join("host"));
        std::fs::create_dir(&out).unwrap();
        std::fs::create_dir(&host).unwrap();
        std::fs::write(out.join(NAME), "sandbox").unwrap();
        std::fs::write(host.join(NAME), "host").unwrap();
        (out, host)
    }

    #[test]
    fn a_plain_file_in_a_plain_folder_opens() {
        let tmp = tempfile::tempdir().unwrap();
        let (out, _) = folders(tmp.path());
        assert_eq!(text(open(&out, NAME).unwrap()), "sandbox");
        assert_eq!(text(open(&out, "SCREENSHOT-1.PNG").unwrap()), "sandbox");
    }

    #[test]
    fn what_is_not_there_or_not_a_file_gives_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let (out, _) = folders(tmp.path());
        std::fs::create_dir(out.join("folder")).unwrap();
        assert!(open(&out, "missing.png").is_none());
        assert!(open(&out, "folder").is_none());
        assert!(open(&tmp.path().join("missing"), NAME).is_none());
        assert!(open(&out.join(NAME), NAME).is_none());
    }

    #[test]
    fn a_junction_in_place_of_the_folder_is_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let (_, host) = folders(tmp.path());
        let link = tmp.path().join("step-999");
        junction(&link, &host);
        assert!(open(&link, NAME).is_none());
    }

    #[test]
    fn a_folder_swapped_for_a_junction_after_it_was_opened_is_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let (out, host) = folders(tmp.path());
        let dir = open_dir(&out).unwrap();
        std::fs::rename(&out, tmp.path().join("moved")).unwrap();
        junction(&out, &host);
        // By path this would now be the host's file.
        assert_eq!(std::fs::read_to_string(out.join(NAME)).unwrap(), "host");
        assert_eq!(text(open_in(&dir, NAME).unwrap()), "sandbox");
    }

    #[test]
    fn a_link_in_place_of_the_file_is_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let (out, host) = folders(tmp.path());
        std::fs::remove_file(out.join(NAME)).unwrap();
        // Links to files need developer mode or the privilege; not every machine has it.
        if std::os::windows::fs::symlink_file(host.join(NAME), out.join(NAME)).is_err() {
            eprintln!("no right to make a link here; skipped");
            return;
        }
        assert_eq!(std::fs::read_to_string(out.join(NAME)).unwrap(), "host");
        assert!(open(&out, NAME).is_none());
    }
}
