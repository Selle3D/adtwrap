//! Where Windows looks for the DLLs this process loads while it runs.

const LOAD_LIBRARY_SEARCH_USER_DIRS: u32 = 0x0000_0400;
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
const BASE_SEARCH_PATH_ENABLE_SAFE_SEARCHMODE: u32 = 0x0000_0001;
const BASE_SEARCH_PATH_PERMANENT: u32 = 0x0000_8000;

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn SetDefaultDllDirectories(flags: u32) -> i32;
    fn SetSearchPathMode(flags: u32) -> i32;
}

/// From now on a DLL loaded by name only is looked for in System32 (and folders added with
/// `AddDllDirectory`), never in the program's own folder, the current folder or PATH. A DLL
/// loaded by full path is not affected. The binary's own imports are covered by its
/// `/DEPENDENTLOADFLAG` link argument instead, since Windows resolves those before `main`.
pub fn system32_only() {
    // SAFETY: two Win32 calls that take only constant flags.
    unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS);
        SetSearchPathMode(BASE_SEARCH_PATH_ENABLE_SAFE_SEARCHMODE | BASE_SEARCH_PATH_PERMANENT);
    }
}
