//! PowerShell Editor Services as a language server for the editor.
//!
//! The bundled PSES (see tools\Get-Pses.ps1) runs in Windows PowerShell over standard input
//! and output. Messages are passed through untouched: the front end's bridge speaks LSP, this
//! side only frames and unframes them.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Stdio};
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

/// The bundled PSES folder: next to the executable when installed or unpacked from the
/// portable zip. Debug builds also look in the source tree; release builds never do, since
/// that path is baked in at compile time and need not exist (or be safe) on another machine.
fn pses_dir(app: &AppHandle) -> Option<PathBuf> {
    let candidates = [
        app.path().resource_dir().ok().map(|d| d.join("pses")),
        cfg!(debug_assertions).then(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pses")),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|d| entry_script(d).is_file())
}

fn entry_script(dir: &std::path::Path) -> PathBuf {
    dir.join("PowerShellEditorServices")
        .join("Start-EditorServices.ps1")
}

/// PSES runs with `-ExecutionPolicy Bypass`, so its entry script must carry Microsoft's
/// valid Authenticode signature before it is started.
fn check_signature(script: &std::path::Path) -> Result<(), String> {
    match adtwrap_inspect::verify_signature(script) {
        Some(sig) if sig.valid && sig.signer.as_deref() == Some("Microsoft Corporation") => Ok(()),
        Some(sig) if sig.valid => Err(format!(
            "{} is signed by {}, not Microsoft; PowerShell Editor Services was not started",
            script.display(),
            sig.signer.as_deref().unwrap_or("an unknown signer")
        )),
        Some(sig) => Err(format!(
            "the signature of {} is not valid ({}); PowerShell Editor Services was not started",
            script.display(),
            sig.status
        )),
        None => Err(format!(
            "{} is not signed; PowerShell Editor Services was not started",
            script.display()
        )),
    }
}

fn quote(p: &std::path::Path) -> String {
    adtwrap_gen::ps::quote(&p.display().to_string())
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
    let entry = entry_script(&dir);
    check_signature(&entry)?;
    let logs = std::env::temp_dir().join("adtwrap-pses");
    std::fs::create_dir_all(&logs).map_err(|e| e.to_string())?;
    let script = format!(
        "& {} -HostName 'adtwrap' -HostProfileId 'adtwrap' -HostVersion '{}' -BundledModulesPath {} -LogPath {} -SessionDetailsPath {} -FeatureFlags @() -AdditionalModules @() -Stdio -LogLevel Warning",
        quote(&entry),
        env!("CARGO_PKG_VERSION"),
        quote(&dir),
        quote(&logs.join("pses.log")),
        quote(&logs.join("session.json")),
    );
    let mut cmd = adtwrap_process::powershell_command();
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
