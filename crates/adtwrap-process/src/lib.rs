//! Starting helper processes the same way everywhere: Windows PowerShell by its full path
//! (never whatever `powershell.exe` the PATH finds first), and without a console window,
//! which the window app would otherwise flash for every helper it starts.

#[cfg(windows)]
#[allow(unsafe_code)]
mod dll_search;
mod job;

#[cfg(windows)]
pub use dll_search::system32_only;
/// Nothing to do outside Windows.
#[cfg(not(windows))]
pub fn system32_only() {}

use std::path::PathBuf;
use std::process::Command;

pub use job::Job;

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

/// Windows PowerShell, hidden.
pub fn powershell_command() -> Command {
    let mut cmd = Command::new(powershell());
    hidden(&mut cmd);
    cmd
}
