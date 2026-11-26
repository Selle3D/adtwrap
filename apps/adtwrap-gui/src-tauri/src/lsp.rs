//! PowerShell Editor Services as a language server for the editor.
//!
//! The bundled PSES (see tools\Get-Pses.ps1) runs in Windows PowerShell over standard input
//! and output. Messages are passed through untouched: the front end's bridge speaks LSP, this
//! side only frames and unframes them.
//!
//! PSES runs with `-ExecutionPolicy Bypass` and loads its modules and DLLs from that folder,
//! which in the portable zip may sit anywhere the user can write. So the window starts it
//! only from a tree exactly as built: every file is opened so that nobody can change, rename
//! or delete it, checked against the SHA-256 list built into the executable (see build.rs),
//! and kept open for as long as PSES runs.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::Mutex;

use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

mod manifest {
    include!(concat!(env!("OUT_DIR"), "/pses_manifest.rs"));
}

struct Running {
    child: Child,
    stdin: ChildStdin,
    /// The PSES files, held so they stay as checked while PSES runs.
    _locked: Vec<File>,
}

#[derive(Default)]
pub struct Lsp {
    inner: Mutex<Option<Running>>,
}

impl Lsp {
    pub fn stop(&self) {
        if let Some(mut r) = self.inner.lock().expect("lsp lock").take() {
            let _ = r.child.kill();
        }
    }
}

/// The bundled PSES folder: next to the executable when installed or unpacked from the
/// portable zip. Debug builds also look in the source tree; release builds never do, since
/// that path is baked in at compile time and need not exist (or be safe) on another machine.
///
/// The resource folder comes from the executable's canonical path, `\\?\C:\...`; Windows
/// PowerShell cannot load modules from such a path, so the prefix is taken off.
fn pses_dir(app: &AppHandle) -> Option<PathBuf> {
    let candidates = [
        app.path()
            .resource_dir()
            .ok()
            .map(|d| PathBuf::from(crate::commands::display(&d)).join("pses")),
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
            "The signature of {} is not valid ({}); PowerShell Editor Services was not started",
            script.display(),
            sig.status
        )),
        None => Err(format!(
            "{} is not signed; PowerShell Editor Services was not started",
            script.display()
        )),
    }
}

/// The manifest key of a path inside the PSES folder; build.rs makes the same.
fn key(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect::<Vec<_>>()
        .join("/")
}

/// Opens every file under `dir` for reading only, sharing it for reading only (no one can
/// write, rename or delete it while it is open, nor rename a folder above it), and checks
/// that the files are exactly those in `manifest` with the same SHA-256. The hash is taken
/// from the open file, so what was checked is what PSES reads. Returns the open files.
fn lock_and_verify(dir: &Path, manifest: &[(&str, &str)]) -> Result<Vec<File>, String> {
    let refuse = |why: String| {
        Err(format!(
            "{why}; PowerShell Editor Services was not started (reinstall adtwrap or unpack \
             the portable zip again)"
        ))
    };
    if manifest.is_empty() {
        return refuse("This build of adtwrap has no list of the PSES files".into());
    }
    let expected: std::collections::HashMap<&str, &str> = manifest.iter().copied().collect();
    let mut seen = std::collections::HashSet::new();
    let mut locked = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for entry in std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", d.display()))?;
            let path = entry.path();
            let ty = entry
                .file_type()
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if ty.is_symlink() {
                return refuse(format!("{} is a link", path.display()));
            }
            if ty.is_dir() {
                dirs.push(path);
                continue;
            }
            let rel = key(path.strip_prefix(dir).unwrap_or(&path));
            let Some(&want) = expected.get(rel.as_str()) else {
                return refuse(format!("{} is not part of PSES as built", path.display()));
            };
            let mut file = open_locked(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if file
                .metadata()
                .map_err(|e| format!("{}: {e}", path.display()))?
                .file_type()
                .is_symlink()
            {
                return refuse(format!("{} is a link", path.display()));
            }
            if sha256(&mut file).map_err(|e| format!("{}: {e}", path.display()))? != want {
                return refuse(format!("{} was changed", path.display()));
            }
            seen.insert(rel);
            locked.push(file);
        }
    }
    if let Some((missing, _)) = manifest.iter().find(|(k, _)| !seen.contains(*k)) {
        return refuse(format!("{missing} is missing from {}", dir.display()));
    }
    Ok(locked)
}

#[cfg(windows)]
fn open_locked(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    // The link itself, not its target: a link is refused, never followed.
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(not(windows))]
fn open_locked(path: &Path) -> std::io::Result<File> {
    File::open(path)
}

fn sha256(file: &mut File) -> std::io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn quote(p: &std::path::Path) -> String {
    adtwrap_gen::ps::quote(&p.display().to_string())
}

/// Starts the server once; later calls report whether it is running. Async, so checking
/// the PSES files (about 300 MB) keeps off the window's main thread.
#[tauri::command(rename_all = "snake_case")]
pub async fn lsp_start(app: AppHandle, lsp: tauri::State<'_, Lsp>) -> Result<bool, String> {
    let mut guard = lsp.inner.lock().expect("lsp lock");
    if let Some(r) = guard.as_mut()
        && r.child.try_wait().map_err(|e| e.to_string())?.is_none()
    {
        return Ok(true);
    }
    let Some(dir) = pses_dir(&app) else {
        return Ok(false);
    };
    // Locked and checked right before the start, and held until PSES is stopped.
    let locked = lock_and_verify(&dir, manifest::PSES_MANIFEST)?;
    let entry = entry_script(&dir);
    check_signature(&entry)?;
    let logs = std::env::temp_dir().join("adtwrap-pses");
    // PSES takes -LogPath as a folder and writes StartEditorServices-<pid>.log and its
    // own logs into it.
    let log_dir = logs.join("logs");
    std::fs::create_dir_all(&log_dir).map_err(|e| e.to_string())?;
    let script = format!(
        "& {} -HostName 'adtwrap' -HostProfileId 'adtwrap' -HostVersion '{}' -BundledModulesPath {} -LogPath {} -SessionDetailsPath {} -FeatureFlags @() -AdditionalModules @() -Stdio -LogLevel Warning",
        quote(&entry),
        env!("CARGO_PKG_VERSION"),
        quote(&dir),
        quote(&log_dir),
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
    *guard = Some(Running {
        child,
        stdin,
        _locked: locked,
    });
    Ok(true)
}

/// Reads `Content-Length` framed messages and hands each to the front end; tells it
/// (`lsp-stopped`) when the server's output ends, which is when the server has stopped.
fn read_frames(stdout: std::process::ChildStdout, app: &AppHandle) {
    read_messages(stdout, app);
    let _ = app.emit("lsp-stopped", ());
}

fn read_messages(stdout: std::process::ChildStdout, app: &AppHandle) {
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

/// Whether the editor may send `message` to PSES. PSES also answers requests such as
/// `evaluate`, `powerShell/*` and `workspace/executeCommand` that run PowerShell, so a
/// script in the window would otherwise be one message away from running code. Only what
/// an editor needs passes: the lifecycle, documents, resolving items, settings, and
/// replies to the server's own requests (they carry no `method`).
fn allowed(message: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(message) else {
        return false;
    };
    // A batch could hide a request behind an allowed one.
    let Some(obj) = v.as_object() else {
        return false;
    };
    let Some(method) = obj.get("method") else {
        return obj.contains_key("id");
    };
    let Some(m) = method.as_str() else {
        return false;
    };
    matches!(
        m,
        "initialize"
            | "initialized"
            | "shutdown"
            | "exit"
            | "$/cancelRequest"
            | "$/setTrace"
            | "completionItem/resolve"
            | "codeAction/resolve"
            | "codeLens/resolve"
            | "documentLink/resolve"
            | "inlayHint/resolve"
            | "workspace/didChangeConfiguration"
            | "workspace/didChangeWatchedFiles"
            | "window/workDoneProgress/cancel"
    ) || m.starts_with("textDocument/")
}

#[tauri::command(rename_all = "snake_case")]
pub fn lsp_send(lsp: tauri::State<'_, Lsp>, message: String) -> Result<(), String> {
    if !allowed(&message) {
        return Err("The editor may not send that message to the language server".into());
    }
    let mut guard = lsp.inner.lock().expect("lsp lock");
    let stdin = &mut guard
        .as_mut()
        .ok_or("The language server is not running")?
        .stdin;
    write!(stdin, "Content-Length: {}\r\n\r\n{message}", message.len())
        .map_err(|e| e.to_string())?;
    stdin.flush().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    #[test]
    fn only_editor_messages_reach_pses() {
        for ok in [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
            r#"{"jsonrpc":"2.0","method":"textDocument/didChange","params":{}}"#,
            r#"{"jsonrpc":"2.0","id":3,"result":[{}]}"#,
        ] {
            assert!(allowed(ok), "{ok}");
        }
        for bad in [
            r#"{"jsonrpc":"2.0","id":2,"method":"evaluate","params":{"expression":"calc"}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"powerShell/runspace","params":{}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"workspace/executeCommand","params":{}}"#,
            r#"[{"jsonrpc":"2.0","id":2,"method":"evaluate"}]"#,
            r#"{"jsonrpc":"2.0","method":7}"#,
            r#"{"jsonrpc":"2.0"}"#,
            "Content-Length: 5\r\n\r\nx",
        ] {
            assert!(!allowed(bad), "{bad}");
        }
    }

    #[test]
    fn only_the_tree_as_built_is_accepted() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::create_dir_all(dir.join("PowerShellEditorServices/bin")).unwrap();
        std::fs::write(
            dir.join("PowerShellEditorServices/Start-EditorServices.ps1"),
            "a",
        )
        .unwrap();
        std::fs::write(dir.join("PowerShellEditorServices/bin/X.dll"), "b").unwrap();
        let (ha, hb) = (hash(b"a"), hash(b"b"));
        let manifest = [
            ("powershelleditorservices/bin/x.dll", hb.as_str()),
            (
                "powershelleditorservices/start-editorservices.ps1",
                ha.as_str(),
            ),
        ];

        let locked = lock_and_verify(dir, &manifest).unwrap();
        assert_eq!(locked.len(), 2);
        if cfg!(windows) {
            // Held files can be read, but not changed, renamed or deleted.
            let dll = dir.join("PowerShellEditorServices/bin/X.dll");
            assert_eq!(std::fs::read(&dll).unwrap(), b"b");
            assert!(std::fs::write(&dll, "evil").is_err());
            assert!(std::fs::rename(&dll, dir.join("moved.dll")).is_err());
            assert!(std::fs::remove_file(&dll).is_err());
            assert!(
                std::fs::rename(dir.join("PowerShellEditorServices"), dir.join("Elsewhere"))
                    .is_err()
            );
        }
        drop(locked);

        assert!(lock_and_verify(dir, &[]).unwrap_err().contains("no list"));
        std::fs::write(dir.join("PowerShellEditorServices/bin/Y.dll"), "c").unwrap();
        let err = lock_and_verify(dir, &manifest).unwrap_err();
        assert!(err.contains("not part of PSES"), "{err}");
        std::fs::remove_file(dir.join("PowerShellEditorServices/bin/Y.dll")).unwrap();
        std::fs::write(dir.join("PowerShellEditorServices/bin/X.dll"), "evil").unwrap();
        let err = lock_and_verify(dir, &manifest).unwrap_err();
        assert!(err.contains("was changed"), "{err}");
        std::fs::remove_file(dir.join("PowerShellEditorServices/bin/X.dll")).unwrap();
        let err = lock_and_verify(dir, &manifest).unwrap_err();
        assert!(err.contains("is missing"), "{err}");
    }

    /// With PSES fetched (tools\Get-Pses.ps1), the tree checks out against the list built
    /// in, and PowerShell still loads its modules while the files are held.
    #[test]
    fn bundled_pses_loads_while_held() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("pses");
        if !cfg!(windows) || !dir.is_dir() {
            return;
        }
        let locked = lock_and_verify(&dir, manifest::PSES_MANIFEST).unwrap();
        check_signature(&entry_script(&dir)).unwrap();
        let script = format!(
            "$ErrorActionPreference = 'Stop'; Import-Module {}; Import-Module {}; 'ok'",
            quote(&dir.join("PSScriptAnalyzer")),
            quote(
                &dir.join("PowerShellEditorServices")
                    .join("PowerShellEditorServices.psd1")
            ),
        );
        let out = adtwrap_process::powershell_command()
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &script,
            ])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "ok",
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        drop(locked);
    }
}
