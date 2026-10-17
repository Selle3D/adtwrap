//! PowerShell Editor Services as a language server for the editor.
//!
//! The bundled PSES (see tools\Get-Pses.ps1) runs in Windows PowerShell over standard input
//! and output. Messages are passed through untouched: the front end's bridge speaks LSP, this
//! side only frames and unframes them.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager};

#[derive(Default)]
pub struct Lsp {
    inner: Mutex<Option<(Child, ChildStdin)>>,
}

impl Lsp {
    pub fn stop(&self) {
        if let Some((mut child, _)) = self.inner.lock().expect("lsp lock").take() {
            let _ = child.kill();
        }
    }
}

/// The bundled PSES folder: next to the executable when installed, in the source tree in
/// development.
fn pses_dir(app: &AppHandle) -> Option<PathBuf> {
    let candidates = [
        app.path().resource_dir().ok().map(|d| d.join("pses")),
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pses")),
    ];
    candidates.into_iter().flatten().find(|d| {
        d.join("PowerShellEditorServices")
            .join("Start-EditorServices.ps1")
            .is_file()
    })
}

fn quote(p: &std::path::Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', "''"))
}

/// Starts the server once; later calls report whether it is running.
#[tauri::command(rename_all = "snake_case")]
pub fn lsp_start(app: AppHandle, lsp: tauri::State<'_, Lsp>) -> Result<bool, String> {
    let mut guard = lsp.inner.lock().expect("lsp lock");
    if let Some((child, _)) = guard.as_mut()
        && child.try_wait().map_err(|e| e.to_string())?.is_none()
    {
        return Ok(true);
    }
    let Some(dir) = pses_dir(&app) else {
        return Ok(false);
    };
    let logs = std::env::temp_dir().join("adtwrap-pses");
    std::fs::create_dir_all(&logs).map_err(|e| e.to_string())?;
    let script = format!(
        "& {} -HostName 'adtwrap' -HostProfileId 'adtwrap' -HostVersion '{}' -BundledModulesPath {} -LogPath {} -SessionDetailsPath {} -FeatureFlags @() -AdditionalModules @() -Stdio -LogLevel Warning",
        quote(
            &dir.join("PowerShellEditorServices")
                .join("Start-EditorServices.ps1")
        ),
        env!("CARGO_PKG_VERSION"),
        quote(&dir),
        quote(&logs.join("pses.log")),
        quote(&logs.join("session.json")),
    );
    let ps = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut cmd = Command::new(ps);
    cmd.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        &script,
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window for the server.
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    std::thread::spawn(move || read_frames(stdout, &app));
    *guard = Some((child, stdin));
    Ok(true)
}

/// Reads `Content-Length` framed messages and hands each to the front end.
fn read_frames(stdout: std::process::ChildStdout, app: &AppHandle) {
    let mut r = BufReader::new(stdout);
    loop {
        let mut len = None;
        loop {
            let mut line = String::new();
            match r.read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some(v) = line.strip_prefix("Content-Length:") {
                len = v.trim().parse::<usize>().ok();
            }
        }
        let Some(len) = len else { continue };
        let mut body = vec![0u8; len];
        if r.read_exact(&mut body).is_err() {
            return;
        }
        let _ = app.emit("lsp-message", String::from_utf8_lossy(&body).into_owned());
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn lsp_send(lsp: tauri::State<'_, Lsp>, message: String) -> Result<(), String> {
    let mut guard = lsp.inner.lock().expect("lsp lock");
    let (_, stdin) = guard.as_mut().ok_or("the language server is not running")?;
    write!(stdin, "Content-Length: {}\r\n\r\n{message}", message.len())
        .map_err(|e| e.to_string())?;
    stdin.flush().map_err(|e| e.to_string())
}
