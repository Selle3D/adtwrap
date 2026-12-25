//! Starting helper processes the same way everywhere: Windows PowerShell by its full path
//! (never whatever `powershell.exe` the PATH finds first), and without a console window,
//! which the window app would otherwise flash for every helper it starts.

#[cfg(windows)]
#[allow(unsafe_code)]
mod dll_search;
mod job;

#[cfg(windows)]
#[allow(unsafe_code)]
mod code_page;

#[cfg(windows)]
pub use dll_search::system32_only;
/// Nothing to do outside Windows.
#[cfg(not(windows))]
pub fn system32_only() {}

use std::borrow::Cow;
use std::path::PathBuf;
use std::process::Command;

pub use job::Job;

/// What a helper process wrote. Windows PowerShell writes to a pipe in the OEM code page
/// (850 on a Swedish computer) unless its script says otherwise, so bytes that are not
/// UTF-8 are read as that; `å` would be lost otherwise.
pub fn text(bytes: &[u8]) -> Cow<'_, str> {
    match std::str::from_utf8(bytes) {
        Ok(s) => Cow::Borrowed(s),
        #[cfg(windows)]
        Err(_) => code_page::oem(bytes).map_or_else(|| String::from_utf8_lossy(bytes), Cow::Owned),
        #[cfg(not(windows))]
        Err(_) => String::from_utf8_lossy(bytes),
    }
}

/// A file's text saved in the ANSI code page (1252 on a Swedish computer), as Regedit
/// saves its older format.
pub fn ansi_text(bytes: &[u8]) -> String {
    #[cfg(windows)]
    if let Some(s) = code_page::ansi(bytes) {
        return s;
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe`.
pub fn powershell() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
}

/// Starts `cmd` without a console window (`CREATE_NO_WINDOW`).
pub fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Starts `cmd` hidden, to live on after this program, without this program's output: a
/// command reading that through a pipe would otherwise wait until `cmd` ends too.
pub fn spawn_apart(cmd: &mut Command) -> std::io::Result<std::process::Child> {
    use std::process::Stdio;
    // Windows gives a child every handle marked for it, not only the three it is told of.
    // Programs started later still get the output: std hands them copies.
    #[cfg(windows)]
    keep_output();
    hidden(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

/// Marks this program's own input and output as not for its children.
#[cfg(windows)]
#[allow(unsafe_code)]
fn keep_output() {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{
        HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation,
    };
    for h in [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ] {
        if !h.is_null() {
            // SAFETY: a standard handle of this process; only its inherit mark changes, and
            // a handle that is not valid gives an error, which leaves things as they were.
            let _ =
                unsafe { SetHandleInformation(HANDLE(h), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)) };
        }
    }
}

/// Windows PowerShell, hidden.
pub fn powershell_command() -> Command {
    let mut cmd = Command::new(powershell());
    hidden(&mut cmd);
    cmd
}
