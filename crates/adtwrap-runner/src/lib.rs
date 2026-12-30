//! Test runs of a built package: on this machine, or in Windows Sandbox.
//!
//! A run starts `Invoke-AppDeployToolkit.exe` with a deployment type and mode, waits for it,
//! then runs the package's detection script. While it runs, the toolkit's log is followed and
//! handed out line by line.
//!
//! In Windows Sandbox the release is copied to a local work folder and mapped read-only; a
//! generated `run.ps1` does the steps inside and writes `results.json` and the logs to a
//! mapped output folder, which this side reads as it fills.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

use adtwrap_core::Inside;
use adtwrap_process::hidden;

pub mod footprint;
#[cfg(windows)]
#[allow(unsafe_code)]
mod no_follow;
#[cfg(not(windows))]
mod no_follow {
    pub fn open(_: &std::path::Path, _: &str) -> Option<std::fs::File> {
        None
    }
}

pub const LAUNCHER: &str = "Invoke-AppDeployToolkit.exe";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}: {1}")]
    Io(String, std::io::Error),
    #[error("{0} is missing; build the package first")]
    NotBuilt(PathBuf),
    #[error("Windows Sandbox is not installed (Windows features: Windows Sandbox)")]
    NoSandbox,
    #[error("the sandbox run did not finish within {0} minutes")]
    Timeout(u64),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

fn io(what: impl AsRef<Path>) -> impl FnOnce(std::io::Error) -> Error {
    let what = what.as_ref().display().to_string();
    move |e| Error::Io(what, e)
}

/// One deployment to run: `Install`, `Uninstall` or `Repair` in a deploy mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub kind: String,
    pub mode: String,
    /// Sandbox only: run the earlier version instead of this one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub previous: bool,
    /// Sandbox only: what the step checks besides its deployment. `repair` removes the
    /// app's main program first and expects the repair to put it back; `close_running`
    /// starts the program first and expects the step to close it; `launch` (with kind
    /// `Launch`, which deploys nothing) starts it and expects it to keep running;
    /// `new_logon` (with kind `NewLogon`, which deploys nothing either) runs the per-user
    /// part's Active Setup entry again as the signed-in user and expects exit 0 and a new
    /// receipt. Others (`uninstall_missing`, `reinstall`) are judged from the result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
}

impl Step {
    pub fn new(kind: &str, mode: &str) -> Self {
        Self {
            kind: kind.into(),
            mode: mode.into(),
            previous: false,
            check: None,
        }
    }

    /// A step with a check.
    pub fn checked(kind: &str, mode: &str, check: &str) -> Self {
        Self {
            check: Some(check.into()),
            ..Self::new(kind, mode)
        }
    }

    /// A step of the earlier version.
    pub fn previous(kind: &str, mode: &str) -> Self {
        Self {
            previous: true,
            ..Self::new(kind, mode)
        }
    }
}

/// What one step did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepResult {
    pub kind: String,
    pub mode: String,
    pub exit_code: i64,
    /// `installed`, `not installed` or `not checked`.
    pub detection: String,
    /// The step ran the earlier version.
    #[serde(default)]
    pub previous: bool,
    /// After a step of this version: whether the earlier version is still installed.
    #[serde(default)]
    pub previous_detection: Option<String>,
    /// The step's number in the run or session, from 1 (sandbox only).
    #[serde(default)]
    pub number: u32,
    /// How long the deployment took.
    #[serde(default)]
    pub seconds: Option<f64>,
    /// The sandbox recorded what the step changed (`out\snap\<number>-*.tsv`).
    #[serde(default)]
    pub footprint: bool,
    /// The step's check, as asked for in [`Step::check`].
    #[serde(default)]
    pub check: Option<String>,
    /// What the sandbox found for a check it runs itself (`repair`, `close_running`,
    /// `launch`).
    #[serde(default)]
    pub check_passed: Option<bool>,
    #[serde(default)]
    pub check_detail: Option<String>,
    /// A screenshot of the sandbox desktop in the output folder (`launch`).
    #[serde(default)]
    pub screenshot: Option<String>,
    /// The programs an install added that people start: the file names of its shortcuts'
    /// targets and of its main program (sandbox only).
    #[serde(default)]
    pub programs: Vec<String>,
}

/// Receives one line of progress or log at a time.
pub type Log<'a> = &'a mut dyn FnMut(&str);

// ---------------------------------------------------------------- this machine

/// Runs `steps` against `release` (the `Release\PSADT` folder) on this machine. The toolkit
/// asks for elevation itself. `log_dir` is the toolkit's log folder, followed while it runs.
pub fn run_local(
    release: &Path,
    detection_script: Option<&Path>,
    steps: &[Step],
    log_dir: &Path,
    log: Log<'_>,
) -> Result<Vec<StepResult>> {
    if steps.iter().any(|s| s.previous) {
        return Err(Error::Other(
            "an earlier version can only be installed first in Windows Sandbox".into(),
        ));
    }
    let launcher = release.join(LAUNCHER);
    if !launcher.is_file() {
        return Err(Error::NotBuilt(launcher));
    }
    let mut out = Vec::new();
    for step in steps {
        log(&format!(
            "adtwrap: {} ({}) on this machine",
            step.kind, step.mode
        ));
        let started = SystemTime::now();
        let clock = Instant::now();
        let mut child = Command::new(&launcher)
            .args(["-DeploymentType", &step.kind, "-DeployMode", &step.mode])
            .current_dir(release)
            .spawn()
            .map_err(io(&launcher))?;
        let mut tail = Tail::new(log_dir, started);
        let status = loop {
            tail.poll(log);
            if let Some(s) = child.try_wait().map_err(io(&launcher))? {
                break s;
            }
            std::thread::sleep(Duration::from_millis(500));
        };
        tail.poll(log);
        let exit_code = i64::from(status.code().unwrap_or(-1));
        log(&format!("adtwrap: exit code {exit_code}"));
        let detection = match detection_script {
            Some(s) => detect(s)?,
            None => "not checked".into(),
        };
        log(&format!("adtwrap: detection says {detection}"));
        out.push(StepResult {
            kind: step.kind.clone(),
            mode: step.mode.clone(),
            exit_code,
            detection,
            previous: false,
            previous_detection: None,
            number: 0,
            seconds: Some((clock.elapsed().as_secs_f64() * 10.0).round() / 10.0),
            footprint: false,
            check: None,
            check_passed: None,
            check_detail: None,
            screenshot: None,
            programs: Vec::new(),
        });
    }
    Ok(out)
}

/// Runs a detection script the way Intune does: installed when it writes something to
/// standard output and exits 0.
pub fn detect(script: &Path) -> Result<String> {
    let out = adtwrap_process::powershell_command()
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script)
        .output()
        .map_err(io(script))?;
    let said = !String::from_utf8_lossy(&out.stdout).trim().is_empty();
    Ok(if out.status.success() && said {
        "installed".into()
    } else {
        "not installed".into()
    })
}

/// Follows the `.log` files in a folder that changed since a point in time.
struct Tail {
    dir: PathBuf,
    since: SystemTime,
    read: BTreeMap<PathBuf, u64>,
    partial: BTreeMap<PathBuf, String>,
    /// Lines passed on so far; past [`MAX_LOG_LINES`] the rest is read but not shown.
    shown: usize,
}

/// Most log lines one run shows. The package under test writes the logs and may write
/// gigabytes; the window keeps every line it is shown.
const MAX_LOG_LINES: usize = 50_000;
/// Most characters of one log line shown, and most kept of a line that has no end yet.
const MAX_LOG_LINE: usize = 4096;

/// `line` cut to [`MAX_LOG_LINE`] characters.
fn shorten(line: &str) -> std::borrow::Cow<'_, str> {
    match line.char_indices().nth(MAX_LOG_LINE) {
        Some((at, _)) => format!("{} …", &line[..at]).into(),
        None => line.into(),
    }
}

impl Tail {
    fn new(dir: &Path, since: SystemTime) -> Self {
        Self {
            dir: dir.into(),
            // Timestamps on network shares and FAT drift; allow a little.
            since: since - Duration::from_secs(2),
            read: BTreeMap::new(),
            partial: BTreeMap::new(),
            shown: 0,
        }
    }

    fn poll(&mut self, log: Log<'_>) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension().is_some_and(|x| x.eq_ignore_ascii_case("log"))
                    && std::fs::metadata(p)
                        .and_then(|m| m.modified())
                        .is_ok_and(|t| t >= self.since)
            })
            .collect();
        files.sort();
        for f in files {
            let from = self.read.get(&f).copied().unwrap_or(0);
            let Ok(mut file) = std::fs::File::open(&f) else {
                continue;
            };
            let Ok(len) = file.metadata().map(|m| m.len()) else {
                continue;
            };
            if len <= from || file.seek(SeekFrom::Start(from)).is_err() {
                continue;
            }
            let mut buf = Vec::new();
            if (&mut file)
                .take(MAX_TAIL_READ)
                .read_to_end(&mut buf)
                .is_err()
            {
                continue;
            }
            self.read.insert(f.clone(), from + buf.len() as u64);
            let text = decode(&buf);
            let mut pending = self.partial.remove(&f).unwrap_or_default();
            pending.push_str(&text);
            let mut lines: Vec<&str> = pending.split('\n').collect();
            let mut rest = lines.pop().unwrap_or_default().to_string();
            // A line with no end in sight is shown as far as it goes, so it cannot grow
            // without bound waiting for its line break.
            if rest.chars().count() > MAX_LOG_LINE {
                lines.push(&rest);
            }
            for line in &lines {
                let line = line.trim_end_matches('\r');
                if line.is_empty() {
                    continue;
                }
                self.shown += 1;
                if self.shown <= MAX_LOG_LINES {
                    log(&shorten(&clean(line)));
                } else if self.shown == MAX_LOG_LINES + 1 {
                    log(&format!(
                        "adtwrap: the logs are longer than {MAX_LOG_LINES} lines; the rest is not shown here, it is in the log files"
                    ));
                }
            }
            if rest.chars().count() > MAX_LOG_LINE {
                rest.clear();
            }
            self.partial.insert(f, rest);
        }
    }
}

/// PSADT writes its log as UTF-8; some installers' logs are UTF-16.
fn decode(buf: &[u8]) -> String {
    let utf16 = buf.len() >= 2
        && buf.len().is_multiple_of(2)
        && buf.iter().skip(1).step_by(2).filter(|b| **b == 0).count() * 2 > buf.len() / 2;
    if utf16 {
        let units: Vec<u16> = buf
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
            .trim_start_matches('\u{feff}')
            .to_string()
    } else {
        String::from_utf8_lossy(buf)
            .trim_start_matches('\u{feff}')
            .to_string()
    }
}

/// The CMTrace format wraps each message in `<![LOG[...]LOG]!>` followed by attributes;
/// only the message is worth showing.
fn clean(line: &str) -> String {
    match (line.find("<![LOG["), line.find("]LOG]!>")) {
        (Some(a), Some(b)) if b > a => line[a + 7..b].to_string(),
        _ => line.to_string(),
    }
}

// ---------------------------------------------------------------- Windows Sandbox

/// `WindowsSandbox.exe`, when the feature is installed.
pub fn sandbox_exe() -> Option<PathBuf> {
    let p = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join(r"System32\WindowsSandbox.exe");
    p.is_file().then_some(p)
}

/// What is running: the ids `wsb list` reports (a sandbox it started has no window
/// process), and `window` for a sandbox window it may not list.
fn running_sandboxes() -> Vec<String> {
    let mut out: Vec<String> = wsb_cli()
        .and_then(|cli| wsb(&cli, &["list"]).ok())
        .and_then(|v| {
            v.get("WindowsSandboxEnvironments")?.as_array().map(|e| {
                e.iter()
                    .filter_map(|s| s.get("Id")?.as_str().map(str::to_string))
                    .collect()
            })
        })
        .unwrap_or_default();
    // By its full path, never one found next to adtwrap.
    let tasklist = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join(r"System32\tasklist.exe");
    let window = hidden(&mut Command::new(tasklist))
        .args(["/FI", "IMAGENAME eq WindowsSandboxRemoteSession.exe", "/NH"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("WindowsSandboxRemoteSession"));
    if window && out.is_empty() {
        out.push("window".into());
    }
    out
}

/// Closes every Windows Sandbox `wsb` lists, whoever started it; what is in them is lost.
/// Returns how many were closed, and whether a sandbox window is still open that `wsb`
/// does not list (one started from its own window), which only its window can close.
pub fn stop_running_sandboxes() -> Result<(usize, bool)> {
    let ids: Vec<String> = running_sandboxes()
        .into_iter()
        .filter(|i| i != "window")
        .collect();
    if let Some(cli) = wsb_cli() {
        for id in &ids {
            wsb(&cli, &["stop", "--id", id])?;
        }
    }
    let left = !running_sandboxes().is_empty();
    Ok((ids.len(), left))
}

/// The error for a sandbox that is already running, with how to close it.
fn already_open(ids: &[String]) -> Error {
    let how = match ids.iter().find(|i| *i != "window") {
        Some(id) => format!("close its window, or run `wsb stop --id {id}`"),
        None => "close its window".into(),
    };
    Error::Other(format!(
        "a Windows Sandbox is already open (Windows runs one at a time); {how}"
    ))
}

/// A prepared sandbox run: `work\package` (the release), `work\run` (script and detection),
/// `work\out` (written by the sandbox) and `work\adtwrap.wsb`.
#[derive(Debug, Clone)]
pub struct SandboxPlan {
    pub work: PathBuf,
    /// For `WindowsSandbox.exe`: starts `run.ps1` at logon.
    pub wsb: PathBuf,
    /// For `wsb.exe start`: the same folders, no logon command.
    pub config: String,
    pub run: PathBuf,
    pub out: PathBuf,
}

/// The sandbox machine: network access, memory and Smart App Control. Windows Sandbox has no
/// setting for the number of processors; it gets all of the host's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Machine {
    pub networking: bool,
    pub memory_mb: u32,
    /// Turn Smart App Control off inside the sandbox. It starts in evaluation mode there and
    /// asks the cloud about every unsigned installer: about two minutes per MSI without
    /// network. Managed computers usually have it off.
    pub smart_app_control_off: bool,
}

impl Default for Machine {
    fn default() -> Self {
        Self {
            networking: false,
            memory_mb: DEFAULT_MEMORY_MB,
            smart_app_control_off: false,
        }
    }
}

/// Windows Sandbox gives 4 GB unless told otherwise; installers and the footprint run
/// faster with more.
pub const DEFAULT_MEMORY_MB: u32 = 8192;

/// How to run a prepared sandbox.
#[derive(Debug, Clone, Copy, Default)]
pub struct SandboxOptions {
    /// Leave the sandbox running after the steps.
    pub keep_open: bool,
    /// Show the sandbox window before the steps, for an interactive run whose dialogs need
    /// a desktop.
    pub show: bool,
}

pub const RUN_PS1: &str = include_str!("run.ps1");
/// In the run folder: installs the package's prerequisites before the first capture.
pub const PREREQUISITES_PS1: &str = "prerequisites.ps1";
pub const SNAPSHOT_PS1: &str = include_str!("snapshot.ps1");

const RUN_COMMAND: &str =
    r"powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\adtwrap\run\run.ps1";

/// Lays out a sandbox run in `work`, which must not exist yet. `previous` is an earlier
/// version's release folder and detection script, mapped for steps marked `previous`. With
/// `footprint`, the sandbox records what every step changes. With `as_user`, the toolkit and
/// detection run as the user signed in to the sandbox (`run\as-user`), as for a package that
/// installs for the user; the sandbox window then has to be shown so someone is signed in.
#[allow(clippy::too_many_arguments)]
pub fn prepare_sandbox(
    release: &Path,
    detection_script: Option<&Path>,
    steps: &[Step],
    work: &Path,
    machine: Machine,
    previous: Option<(&Path, Option<&Path>)>,
    footprint: bool,
    as_user: bool,
) -> Result<SandboxPlan> {
    if !release.join(LAUNCHER).is_file() {
        return Err(Error::NotBuilt(release.join(LAUNCHER)));
    }
    let package = work.join("package");
    let run = work.join("run");
    let out = work.join("out");
    copy_tree(release, &package)?;
    std::fs::create_dir_all(&run).map_err(io(&run))?;
    std::fs::create_dir_all(out.join("logs")).map_err(io(&out))?;
    write(&run.join("run.ps1"), &crlf(RUN_PS1))?;
    if footprint {
        write(&run.join("snapshot.ps1"), &crlf(SNAPSHOT_PS1))?;
    }
    if machine.smart_app_control_off {
        write(&run.join("smart-app-control-off"), "")?;
    }
    if as_user {
        write(&run.join("as-user"), "")?;
    }
    write(
        &run.join("steps.json"),
        &serde_json::to_string_pretty(steps).expect("steps serialise"),
    )?;
    if let Some(d) = detection_script {
        copy_file(d, &run.join("detect.ps1"))?;
    }
    let previous_dir = match previous {
        Some((rel, detect)) => {
            if !rel.join(LAUNCHER).is_file() {
                return Err(Error::NotBuilt(rel.join(LAUNCHER)));
            }
            let dir = work.join("previous");
            copy_tree(rel, &dir)?;
            if let Some(d) = detect {
                copy_file(d, &run.join("detect-previous.ps1"))?;
            }
            Some(dir)
        }
        None => {
            if steps.iter().any(|s| s.previous) {
                return Err(Error::Other(
                    "a step needs the earlier version, but none was given".into(),
                ));
            }
            None
        }
    };
    let wsb = work.join("adtwrap.wsb");
    let p = previous_dir.as_deref();
    write(&wsb, &wsb_xml(&package, &run, &out, p, machine, true))?;
    Ok(SandboxPlan {
        work: work.into(),
        wsb,
        config: wsb_xml(&package, &run, &out, p, machine, false),
        run,
        out,
    })
}

/// A setup run in Windows Sandbox for what it leaves behind rather than to deploy it: the
/// MSI an EXE carries, unpacked, or an answer file recorded on the sandbox desktop. What
/// it writes to `{out}` (in `arguments`) comes back in `out\result`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Tool {
    /// What it does, for the log: `Unpacking the MSI`.
    pub what: String,
    /// The setup's file name in the package's Files folder.
    pub installer: String,
    /// Its arguments, with `{out}` for the folder whose contents come back. Each is tried
    /// in turn until something comes back.
    pub arguments: Vec<String>,
    /// It needs someone at the sandbox desktop: it runs as the signed-in user, with that
    /// user's administrator rights, and the sandbox window is shown.
    pub interactive: bool,
}

/// The exit code of a setup or step that was stopped because it did not end by itself.
pub const TIMED_OUT: i64 = -2;

/// Lays out a sandbox run of `tool` in `work`: the files of `files` (a package's Files
/// folder) read-only, the setup run from there, nothing deployed and nothing recorded.
pub fn prepare_tool(
    files: &Path,
    tool: &Tool,
    work: &Path,
    machine: Machine,
) -> Result<SandboxPlan> {
    let name = tool.installer.as_str();
    if name.is_empty() || name.contains(['\\', '/', ':']) || name == "." || name == ".." {
        return Err(Error::Other(format!(
            "`{name}` is not a file name in Files"
        )));
    }
    if !files.join(name).is_file() {
        return Err(Error::Other(format!(
            "{} is not there; the setup must be in the package's Files folder",
            files.join(name).display()
        )));
    }
    let package = work.join("package");
    let run = work.join("run");
    let out = work.join("out");
    copy_tree(files, &package)?;
    std::fs::create_dir_all(&run).map_err(io(&run))?;
    std::fs::create_dir_all(out.join("logs")).map_err(io(&out))?;
    write(&run.join("run.ps1"), &crlf(RUN_PS1))?;
    if machine.smart_app_control_off {
        write(&run.join("smart-app-control-off"), "")?;
    }
    write(
        &run.join("steps.json"),
        &serde_json::to_string_pretty(&[Step::new("Tool", "Silent")]).expect("steps serialise"),
    )?;
    write(
        &run.join("tool.json"),
        &serde_json::to_string_pretty(tool).expect("tool serialises"),
    )?;
    let wsb = work.join("adtwrap.wsb");
    write(&wsb, &wsb_xml(&package, &run, &out, None, machine, true))?;
    Ok(SandboxPlan {
        work: work.into(),
        wsb,
        config: wsb_xml(&package, &run, &out, None, machine, false),
        run,
        out,
    })
}

/// Windows PowerShell 5.1 reads scripts with Windows line ends most reliably.
fn crlf(text: &str) -> String {
    text.replace('\n', "\r\n").replace("\r\r\n", "\r\n")
}

fn write(path: &Path, text: &str) -> Result<()> {
    std::fs::write(path, text).map_err(io(path))
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The sandbox configuration: the package and the script read-only, the output writable,
/// no network unless asked for, the memory asked for, an earlier version read-only when
/// given, and, with `logon`, `run.ps1` started at logon.
pub fn wsb_xml(
    package: &Path,
    run: &Path,
    out: &Path,
    previous: Option<&Path>,
    machine: Machine,
    logon: bool,
) -> String {
    let folder = |host: &Path, inside: &str, ro: bool| {
        format!(
            "    <MappedFolder>\r\n      <HostFolder>{}</HostFolder>\r\n      <SandboxFolder>{inside}</SandboxFolder>\r\n      <ReadOnly>{ro}</ReadOnly>\r\n    </MappedFolder>\r\n",
            xml(&host.display().to_string())
        )
    };
    let logon = if logon {
        format!("  <LogonCommand>\r\n    <Command>{RUN_COMMAND}</Command>\r\n  </LogonCommand>\r\n")
    } else {
        String::new()
    };
    format!(
        "<Configuration>\r\n  <MemoryInMB>{}</MemoryInMB>\r\n  <Networking>{}</Networking>\r\n  <ClipboardRedirection>Disable</ClipboardRedirection>\r\n  <PrinterRedirection>Disable</PrinterRedirection>\r\n  <MappedFolders>\r\n{}{}{}{}  </MappedFolders>\r\n{logon}</Configuration>\r\n",
        machine.memory_mb,
        if machine.networking {
            "Default"
        } else {
            "Disable"
        },
        folder(package, r"C:\adtwrap\package", true),
        folder(run, r"C:\adtwrap\run", true),
        folder(out, r"C:\adtwrap\out", false),
        previous
            .map(|p| folder(p, r"C:\adtwrap\previous", true))
            .unwrap_or_default(),
    )
}

/// `wsb.exe`, the command line of the Windows Sandbox app, when installed.
pub fn wsb_cli() -> Option<PathBuf> {
    let p = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)?
        .join(r"Microsoft\WindowsApps\wsb.exe");
    p.exists().then_some(p)
}

fn wsb(cli: &Path, args: &[&str]) -> Result<serde_json::Value> {
    let out = hidden(&mut Command::new(cli))
        .args(args)
        .arg("--raw")
        .output()
        .map_err(io(cli))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let value = serde_json::from_str(text.trim()).unwrap_or(serde_json::Value::Null);
    if out.status.success() {
        Ok(value)
    } else {
        Err(Error::Other(format!(
            "wsb {}: {}",
            args.first().unwrap_or(&""),
            value
                .get("Message")
                .and_then(|m| m.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| text.trim().to_string())
        )))
    }
}

/// Starts the sandbox and follows the run until `run.ps1` reports it is done.
///
/// With `wsb.exe` the sandbox starts without a window, the steps run as SYSTEM (as a real
/// deployment does) and the sandbox is stopped from outside afterwards. Only an interactive
/// run shows the sandbox window first (its dialogs need a desktop); "keep open" shows it
/// when the run is done. Without `wsb.exe` the sandbox window runs `run.ps1` at logon and
/// shuts itself down.
///
/// Setting `cancel` stops following the run: with `wsb.exe` the sandbox is stopped (even
/// with "keep open"); without it, the sandbox window finishes the run and closes itself.
pub fn run_sandbox(
    plan: &SandboxPlan,
    opts: SandboxOptions,
    timeout: Duration,
    cancel: &AtomicBool,
    log: Log<'_>,
) -> Result<Vec<StepResult>> {
    let exe = sandbox_exe().ok_or(Error::NoSandbox)?;
    let open = running_sandboxes();
    if !open.is_empty() {
        return Err(already_open(&open));
    }
    let Some(cli) = wsb_cli() else {
        if !opts.keep_open {
            write(&plan.run.join("self-close"), "")?;
        }
        log("adtwrap: starting Windows Sandbox; the first start takes a minute");
        Command::new(&exe)
            .arg(&plan.wsb)
            .spawn()
            .map_err(io(&exe))?;
        return follow_sandbox(&plan.out, timeout, log, &mut || {
            if cancel.load(Ordering::Relaxed) {
                Watch::Failed(
                    "cancelled; the sandbox window finishes the run and closes by itself".into(),
                )
            } else {
                Watch::Running
            }
        });
    };

    log("adtwrap: starting Windows Sandbox");
    let id = start_wsb(&cli, &plan.config)?;
    let connect = || connect_wsb(&cli, &id);
    let mut exec = Exec::new(&cli, &id, &plan.out, "");
    let result = (|| {
        if opts.show {
            connect()?;
            wait_for_desktop(&cli, &id, cancel, log)?;
        }
        log("adtwrap: running the steps as SYSTEM");
        follow_sandbox(&plan.out, timeout, log, &mut || {
            if cancel.load(Ordering::Relaxed) {
                Watch::Failed("cancelled".into())
            } else {
                exec.watch()
            }
        })
    })();
    exec.kill();
    let cancelled = cancel.load(Ordering::Relaxed);
    if opts.keep_open && !cancelled {
        if !opts.show {
            let _ = connect();
        }
        log(&format!(
            "adtwrap: Windows Sandbox stays open; close its window (or `wsb stop --id {id}`) before the next test"
        ));
    } else {
        let _ = wsb(&cli, &["stop", "--id", &id]);
        log("adtwrap: Windows Sandbox closed");
    }
    result
}

/// `wsb start` with a configuration; the new sandbox's id.
fn start_wsb(cli: &Path, config: &str) -> Result<String> {
    let started = wsb(cli, &["start", "--config", config])?;
    started
        .get("Id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| Error::Other(format!("wsb start gave no id: {started}")))
}

/// Opens the sandbox's window, which stays open after adtwrap.
fn connect_wsb(cli: &Path, id: &str) -> Result<()> {
    adtwrap_process::spawn_apart(Command::new(cli).args(["connect", "--id", id]))
        .map(|_| ())
        .map_err(io(cli))
}

/// Waits until the sandbox user has logged on: dialogs need that desktop. Setting `cancel`
/// stops waiting.
fn wait_for_desktop(cli: &Path, id: &str, cancel: &AtomicBool, log: Log<'_>) -> Result<()> {
    log("adtwrap: waiting for the sandbox desktop");
    let start = Instant::now();
    let probe = [
        "exec",
        "--id",
        id,
        "-c",
        "cmd.exe /c exit 0",
        "-r",
        "ExistingLogin",
    ];
    while wsb(cli, &probe).is_err() {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Other("cancelled".into()));
        }
        if start.elapsed() > Duration::from_secs(180) {
            return Err(Error::Other(
                "the sandbox desktop did not come up within 3 minutes".into(),
            ));
        }
        std::thread::sleep(Duration::from_secs(5));
    }
    Ok(())
}

/// How the process running `run.ps1` is doing, as [`follow_sandbox`] sees it.
pub enum Watch {
    Running,
    /// It ended; whatever the run left behind is all there will be.
    Ended,
    Failed(String),
}

/// `wsb exec` running `run.ps1` as SYSTEM. A sandbox that is still booting refuses the
/// command, so it is started again until `run.ps1` has begun (its transcript appears).
struct Exec<'a> {
    cli: &'a Path,
    id: &'a str,
    out: PathBuf,
    command: String,
    child: Option<std::process::Child>,
    since: Instant,
    last_try: Option<Instant>,
}

impl<'a> Exec<'a> {
    /// How long a booting sandbox may take to accept the run.
    const START_LIMIT: Duration = Duration::from_secs(300);

    /// `run.ps1` with `args`, writing to `out` (whose `transcript.log` shows it has begun).
    fn new(cli: &'a Path, id: &'a str, out: &Path, args: &str) -> Self {
        Self {
            cli,
            id,
            out: out.into(),
            command: format!("{RUN_COMMAND}{args}"),
            child: None,
            since: Instant::now(),
            last_try: None,
        }
    }

    fn started(&self) -> bool {
        self.out.join("transcript.log").exists()
    }

    fn watch(&mut self) -> Watch {
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(None) => return Watch::Running,
                Ok(Some(_)) | Err(_) => self.child = None,
            }
            if self.started() {
                return Watch::Ended;
            }
        }
        if self.started() {
            // Started by an earlier attempt whose wsb process has gone; the files tell.
            return Watch::Ended;
        }
        if self.since.elapsed() > Self::START_LIMIT {
            return Watch::Failed("the sandbox did not accept the run within 5 minutes".into());
        }
        if self
            .last_try
            .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        {
            return Watch::Running;
        }
        self.last_try = Some(Instant::now());
        match hidden(Command::new(self.cli).args([
            "exec",
            "--id",
            self.id,
            "-c",
            &self.command,
            "-r",
            "System",
            "--raw",
        ]))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        {
            Ok(c) => {
                self.child = Some(c);
                Watch::Running
            }
            Err(e) => Watch::Failed(format!("wsb exec: {e}")),
        }
    }

    fn kill(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// How long a run may stay silent, once the process that ran it has ended, before it
/// counts as stopped: whatever was still being copied out has landed by then.
const QUIET_LIMIT: Duration = Duration::from_secs(60);

/// Reads a sandbox run's output folder `out` until `done` appears, or the run has ended and
/// its files stop changing, or the time runs out.
pub fn follow_sandbox(
    out: &Path,
    timeout: Duration,
    log: Log<'_>,
    watch: &mut dyn FnMut() -> Watch,
) -> Result<Vec<StepResult>> {
    let start = Instant::now();
    let since = SystemTime::now() - Duration::from_secs(3600);
    let mut transcript = Tail::new(out, since);
    let mut logs = Tail::new(&out.join("logs"), since);
    let mut size = 0;
    let mut last_change = Instant::now();
    loop {
        transcript.poll(log);
        logs.poll(log);
        if out.join("done").is_file() {
            transcript.poll(log);
            logs.poll(log);
            return read_results(out);
        }
        let now_size = folder_size(out);
        if now_size != size {
            size = now_size;
            last_change = Instant::now();
        }
        match watch() {
            Watch::Running => {}
            Watch::Failed(why) => return Err(Error::Other(why)),
            Watch::Ended if last_change.elapsed() > QUIET_LIMIT => {
                return Err(Error::Other(
                    "the run inside the sandbox stopped before it finished; see transcript.log in the sandbox folder".into(),
                ));
            }
            Watch::Ended => {}
        }
        if start.elapsed() > timeout {
            return Err(Error::Timeout(timeout.as_secs() / 60));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Total size of the files under a folder, to notice that a run is still writing.
fn folder_size(dir: &Path) -> u64 {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(std::fs::Metadata::is_file)
        .map(|m| m.len())
        .sum()
}

// ---------------------------------------------------------------- sessions

/// A Windows Sandbox kept running between steps, so a packager can go step by step and look
/// around in between: install an earlier version, install this one, start the app by hand,
/// uninstall. It is plain data: the caller keeps it, so a window that was closed can pick
/// the session up again.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxSession {
    pub id: String,
    /// The prepared folders (`package`, `run`, `out`).
    pub work: PathBuf,
    /// Steps run so far; step `n` writes to `out\step-<n>`.
    pub steps: u32,
}

/// How long one session step may take: longer than the deployment in it, which `run.ps1`
/// stops after 30 minutes and then still records.
const STEP_TIMEOUT: Duration = Duration::from_secs(45 * 60);

impl SandboxSession {
    /// Starts the sandbox for a session laid out by [`prepare_sandbox`] (its steps list is
    /// not used), opens its window and records the machine before the first step.
    pub fn start(plan: &SandboxPlan, log: Log<'_>) -> Result<Self> {
        sandbox_exe().ok_or(Error::NoSandbox)?;
        let cli = wsb_cli().ok_or_else(|| {
            Error::Other(
                "a sandbox session needs the Windows Sandbox command line (wsb.exe), which comes with Windows 11 24H2".into(),
            )
        })?;
        let open = running_sandboxes();
        if !open.is_empty() {
            return Err(already_open(&open));
        }
        log("adtwrap: starting Windows Sandbox");
        let id = start_wsb(&cli, &plan.config)?;
        let mut session = Self {
            id,
            work: plan.work.clone(),
            steps: 0,
        };
        let begun = (|| {
            connect_wsb(&cli, &session.id)?;
            wait_for_desktop(&cli, &session.id, &AtomicBool::new(false), log)?;
            // Step 0 runs no deployment: it takes the machine's picture before anything.
            session.run(&[], log).map(|_| ())
        })();
        if let Err(e) = begun {
            let _ = wsb(&cli, &["stop", "--id", &session.id]);
            return Err(e);
        }
        log("adtwrap: the session is ready; its sandbox stays open until you end it");
        Ok(session)
    }

    /// Whether its sandbox is still running.
    pub fn alive(&self) -> bool {
        running_sandboxes().contains(&self.id)
    }

    /// Opens the sandbox window again.
    pub fn connect(&self) -> Result<()> {
        let cli = wsb_cli().ok_or(Error::NoSandbox)?;
        connect_wsb(&cli, &self.id)
    }

    /// Runs one step in the running sandbox and returns what it did. `Detect` only checks
    /// detection; `Snapshot` also records what differs from the start.
    pub fn run_step(&mut self, step: &Step, log: Log<'_>) -> Result<StepResult> {
        if !self.alive() {
            return Err(Error::Other(
                "the session's sandbox is no longer running; start a new session".into(),
            ));
        }
        let mut results = self.run(std::slice::from_ref(step), log)?;
        results
            .pop()
            .ok_or_else(|| Error::Other("the step gave no result".into()))
    }

    fn run(&mut self, steps: &[Step], log: Log<'_>) -> Result<Vec<StepResult>> {
        let cli = wsb_cli().ok_or(Error::NoSandbox)?;
        let n = if steps.is_empty() { 0 } else { self.steps + 1 };
        let out = self.work.join("out").join(format!("step-{n}"));
        if out.exists() {
            std::fs::remove_dir_all(&out).map_err(io(&out))?;
        }
        // No steps: run\steps.json, written before the sandbox started, is empty.
        let step = match steps {
            [] => String::new(),
            [s] => {
                // These go on a command line: letters (and `_` in a check name) only.
                let word = |w: &str| {
                    !w.is_empty() && w.chars().all(|c| c.is_ascii_alphabetic() || c == '_')
                };
                let check = s.check.as_deref().unwrap_or("x");
                if !word(&s.kind) || !word(&s.mode) || !word(check) {
                    return Err(Error::Other(format!("not a step: {} ({})", s.kind, s.mode)));
                }
                let previous = if s.previous { " -Earlier" } else { "" };
                let check = s
                    .check
                    .as_deref()
                    .map(|c| format!(" -Check {c}"))
                    .unwrap_or_default();
                format!(" -Kind {} -Mode {}{previous}{check}", s.kind, s.mode)
            }
            _ => return Err(Error::Other("a session runs one step at a time".into())),
        };
        let args = format!(r"{step} -Out C:\adtwrap\out\step-{n} -First {}", n.max(1));
        let mut exec = Exec::new(&cli, &self.id, &out, &args);
        let results = follow_sandbox(&out, STEP_TIMEOUT, log, &mut || exec.watch());
        exec.kill();
        let results = results?;
        if !steps.is_empty() {
            self.steps = n;
        }
        Ok(results)
    }

    /// The output folder of step `n`.
    pub fn out(&self, n: u32) -> PathBuf {
        self.work.join("out").join(format!("step-{n}"))
    }

    /// Puts a new build into the session, with its detection script: the folder is mapped
    /// live, so the next step runs it. The steps after this detect with the script that belongs to the build. No script removes the old one.
    pub fn update_package(&self, release: &Path, detection_script: Option<&Path>) -> Result<()> {
        if !release.join(LAUNCHER).is_file() {
            return Err(Error::NotBuilt(release.join(LAUNCHER)));
        }
        // What is in the folder is removed below: it must be the one the session made.
        let work = Inside::new(self.work.parent().unwrap_or(&self.work));
        for dir in [self.work.join("run"), self.work.join("package")] {
            work.check(&dir).map_err(io(&dir))?;
        }
        let detect = self.work.join("run").join("detect.ps1");
        match detection_script {
            Some(d) => {
                copy_file(d, &detect)?;
            }
            None if detect.exists() => std::fs::remove_file(&detect).map_err(io(&detect))?,
            None => {}
        }
        let package = self.work.join("package");
        for entry in std::fs::read_dir(&package).map_err(io(&package))?.flatten() {
            let p = entry.path();
            let r = if p.is_dir() {
                std::fs::remove_dir_all(&p)
            } else {
                std::fs::remove_file(&p)
            };
            r.map_err(io(&p))?;
        }
        copy_tree(release, &package)
    }

    /// Closes the sandbox.
    pub fn end(self) -> Result<()> {
        match wsb_cli() {
            Some(cli) if self.alive() => wsb(&cli, &["stop", "--id", &self.id]).map(|_| ()),
            _ => Ok(()),
        }
    }
}

/// What step `number` changed (`since_start` false) or what differs after it from before the
/// first step (`since_start` true), as written in the sandbox; `None` when not recorded.
pub fn step_difference(out: &Path, number: u32, since_start: bool) -> Option<(PathBuf, String)> {
    let which = if since_start { "start" } else { "step" };
    let path = out.join("snap").join(format!("{number}-{which}.tsv"));
    let text = read_capped(&path, MAX_SNAP).ok()?;
    Some((path, text.trim_start_matches('\u{feff}').to_string()))
}

/// Opens the screenshot step `r` reports in its output folder `out`. The sandbox writes the
/// report and the folder, and may still be running: only the name `run.ps1` gives that step's
/// screenshot counts, and nothing the sandbox put in its way is followed.
pub fn open_screenshot(out: &Path, r: &StepResult) -> Option<std::fs::File> {
    let name = format!("screenshot-{}.png", r.number);
    if r.screenshot.as_deref() != Some(name.as_str()) {
        return None;
    }
    no_follow::open(out, &name)
}

/// Most `results.json` may hold; the sandbox writes it, so it is not trusted to be small.
const MAX_RESULTS: u64 = 16 << 20;
/// Most a step's `snap\*.tsv` may hold.
const MAX_SNAP: u64 = 64 << 20;
/// Most the log follower reads from one file per pass; the rest waits for the next.
const MAX_TAIL_READ: u64 = 4 << 20;

/// A file the sandbox wrote, read as text, or an error when it is larger than `max`.
fn read_capped(path: &Path, max: u64) -> std::io::Result<String> {
    let file = std::fs::File::open(path)?;
    let mut buf = Vec::new();
    file.take(max + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max {
        return Err(std::io::Error::other(format!(
            "larger than {} MB, more than a test writes",
            max >> 20
        )));
    }
    String::from_utf8(buf).map_err(std::io::Error::other)
}

pub fn read_results(out: &Path) -> Result<Vec<StepResult>> {
    let path = out.join("results.json");
    let text = read_capped(&path, MAX_RESULTS).map_err(io(&path))?;
    // Windows PowerShell writes a BOM.
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text).map_err(|e| Error::Other(format!("{}: {e}", path.display())))
}

/// The most lines and bytes a list the sandbox writes may hold: a package logs to a folder or
/// two and brings a few frameworks.
const MAX_LIST: usize = 32;
const MAX_LIST_SIZE: u64 = 64 << 10;

/// The folders the toolkit logged to in the run or step with the output folder `out`, as
/// `run.ps1` wrote them.
pub fn log_dirs(out: &Path) -> Vec<String> {
    read_list(out, "log-dirs.txt")
}

/// The folders under WindowsApps that hold an MSIX framework after step `number`.
pub fn frameworks(out: &Path, number: u32) -> Vec<String> {
    read_list(out, &format!("frameworks-{number}.txt"))
}

/// A short list `run.ps1` wrote in `out`. The sandbox can write there too, so no link is
/// followed, and a file larger than a list of folders is no list.
fn read_list(out: &Path, name: &str) -> Vec<String> {
    let Some(file) = no_follow::open(out, name) else {
        return Vec::new();
    };
    let mut buf = Vec::new();
    if file.take(MAX_LIST_SIZE + 1).read_to_end(&mut buf).is_err()
        || buf.len() as u64 > MAX_LIST_SIZE
    {
        return Vec::new();
    }
    String::from_utf8_lossy(&buf)
        .lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}').to_string())
        .filter(|l| !l.is_empty())
        .take(MAX_LIST)
        .collect()
}

/// Copies one file of a package into the sandbox's folders; see [`copy_tree`].
fn copy_file(from: &Path, to: &Path) -> Result<()> {
    let source = Inside::new(from.parent().unwrap_or(from));
    let dest = Inside::new(to.parent().unwrap_or(to));
    dest.copy_from(&source, from, to)
        .map(drop)
        .map_err(io(from))
}

/// Copies a package's folder into the sandbox's. Others can write in the package's, and what
/// runs in the sandbox reads the copy: a link there would hand it whatever file of the
/// packager's it points at.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    let source = Inside::new(from.parent().unwrap_or(from));
    source.check(from).map_err(io(from))?;
    std::fs::create_dir_all(to).map_err(io(to))?;
    let inside = Inside::new(to);
    for entry in walkdir::WalkDir::new(from) {
        let entry = entry.map_err(|e| Error::Other(e.to_string()))?;
        let rel = entry.path().strip_prefix(from).expect("inside the tree");
        let dest = to.join(rel);
        if entry.file_type().is_dir() {
            source.check(entry.path()).map_err(io(entry.path()))?;
            if !rel.as_os_str().is_empty() {
                inside.create_dir_all(&dest).map_err(io(&dest))?;
            }
        } else {
            inside
                .copy_from(&source, entry.path(), &dest)
                .map_err(io(entry.path()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link in a package would hand the sandbox a file of the packager's.
    #[cfg(windows)]
    #[test]
    fn a_link_in_a_package_does_not_reach_the_sandbox() {
        let tmp = tempfile::tempdir().unwrap();
        let (package, own) = (tmp.path().join("PSADT"), tmp.path().join("own"));
        for d in [&package, &own] {
            std::fs::create_dir(d).unwrap();
            std::fs::write(d.join("file.txt"), "x").unwrap();
        }
        copy_tree(&package, &tmp.path().join("copy")).unwrap();
        assert!(tmp.path().join("copy").join("file.txt").is_file());
        let link = package.join("Files");
        let made = std::process::Command::new("cmd.exe")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&own)
            .output()
            .unwrap();
        assert!(made.status.success());
        let to = tmp.path().join("copy2");
        assert!(copy_tree(&package, &to).is_err());
        assert!(!to.join("Files").join("file.txt").exists());
        // Nor does one in the package's place.
        assert!(copy_tree(&link, &tmp.path().join("copy3")).is_err());
    }

    #[test]
    fn a_list_of_log_folders_is_short() {
        let tmp = tempfile::tempdir().unwrap();
        let write = |text: String| std::fs::write(tmp.path().join("log-dirs.txt"), text).unwrap();
        assert!(log_dirs(tmp.path()).is_empty());
        write("\u{feff}C:\\Logs\r\n\r\n D:\\More \r\n".into());
        if cfg!(windows) {
            assert_eq!(log_dirs(tmp.path()), [r"C:\Logs", r"D:\More"]);
        }
        write("C:\\Logs\n".repeat(1000));
        assert!(log_dirs(tmp.path()).len() <= MAX_LIST);
        write("x".repeat(MAX_LIST_SIZE as usize + 1));
        assert!(log_dirs(tmp.path()).is_empty());
    }

    #[test]
    fn the_log_follower_shows_a_bounded_amount() {
        let tmp = tempfile::tempdir().unwrap();
        let since = SystemTime::now();
        let mut text = "line\r\n".repeat(MAX_LOG_LINES + 10);
        text.push_str(&"y".repeat(MAX_LOG_LINE * 3));
        std::fs::write(tmp.path().join("big.log"), &text).unwrap();
        let mut tail = Tail::new(tmp.path(), since);
        let mut shown = Vec::new();
        for _ in 0..4 {
            tail.poll(&mut |l: &str| shown.push(l.to_string()));
        }
        assert_eq!(shown.len(), MAX_LOG_LINES + 1);
        assert!(shown.last().unwrap().contains("not shown here"));
        assert!(
            tail.partial
                .values()
                .all(|p| p.chars().count() <= MAX_LOG_LINE)
        );
        assert!(shorten(&"z".repeat(MAX_LOG_LINE + 5)).chars().count() <= MAX_LOG_LINE + 2);
    }

    #[test]
    fn a_sandbox_file_past_its_cap_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("results.json");
        std::fs::write(&f, "x".repeat(11)).unwrap();
        assert!(read_capped(&f, 10).is_err());
        assert_eq!(read_capped(&f, 11).unwrap().len(), 11);
    }

    #[test]
    fn cmtrace_lines_are_reduced_to_the_message() {
        assert_eq!(
            clean(r#"<![LOG[Installing 7-Zip]LOG]!><time="10:00:00" date="10-17-2026">"#),
            "Installing 7-Zip"
        );
        assert_eq!(clean("plain"), "plain");
    }

    #[test]
    fn utf16_logs_are_decoded() {
        let bytes: Vec<u8> = "\u{feff}MSI log\r\n"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(decode(&bytes), "MSI log\r\n");
        assert_eq!(decode(b"utf8"), "utf8");
    }

    #[test]
    fn tail_hands_out_whole_lines_as_they_arrive() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("a.log");
        let mut tail = Tail::new(tmp.path(), SystemTime::now());
        std::fs::write(&f, "one\r\ntw").unwrap();
        let mut got = Vec::new();
        tail.poll(&mut |l| got.push(l.to_string()));
        assert_eq!(got, ["one"]);
        std::fs::write(&f, "one\r\ntwo\r\n").unwrap();
        tail.poll(&mut |l| got.push(l.to_string()));
        assert_eq!(got, ["one", "two"]);
    }

    #[test]
    fn a_tool_run_maps_the_files_and_runs_one_tool_step() {
        let tmp = tempfile::tempdir().unwrap();
        let files = tmp.path().join("Files");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("setup.exe"), "MZ").unwrap();
        let tool = Tool {
            what: "Unpacking the setup".into(),
            installer: "setup.exe".into(),
            arguments: vec![r#"/extract:"{out}""#.into()],
            interactive: false,
        };
        let plan =
            prepare_tool(&files, &tool, &tmp.path().join("work"), Machine::default()).unwrap();
        assert!(plan.work.join(r"package\setup.exe").is_file());
        let steps = std::fs::read_to_string(plan.run.join("steps.json")).unwrap();
        assert!(steps.contains(r#""kind": "Tool""#), "{steps}");
        let json = std::fs::read_to_string(plan.run.join("tool.json")).unwrap();
        assert!(
            json.contains("{out}") && json.contains("setup.exe"),
            "{json}"
        );
        assert!(plan.config.contains("<ReadOnly>true</ReadOnly>"));

        // Only a file in Files, by its name.
        for bad in [r"..\setup.exe", "C:setup.exe", "missing.exe", ""] {
            let t = Tool {
                installer: bad.into(),
                ..tool.clone()
            };
            assert!(
                prepare_tool(
                    &files,
                    &t,
                    &tmp.path().join(format!("w{}", bad.len())),
                    Machine::default()
                )
                .is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn sandbox_layout_and_configuration() {
        let tmp = tempfile::tempdir().unwrap();
        let release = tmp.path().join("Release").join("PSADT");
        std::fs::create_dir_all(release.join("Files")).unwrap();
        std::fs::write(release.join(LAUNCHER), b"").unwrap();
        std::fs::write(release.join("Files").join("a.msi"), b"x").unwrap();
        let detect = tmp.path().join("Detect.ps1");
        std::fs::write(&detect, "'Installed'").unwrap();
        let work = tmp.path().join("work & co");
        let plan = prepare_sandbox(
            &release,
            Some(&detect),
            &[
                Step::new("Install", "Silent"),
                Step::new("Uninstall", "Silent"),
            ],
            &work,
            Machine::default(),
            None,
            true,
            false,
        )
        .unwrap();
        assert!(work.join("package").join("Files").join("a.msi").is_file());
        assert!(!work.join("run").join("smart-app-control-off").exists());
        assert!(!work.join("run").join("as-user").exists());
        assert!(work.join("run").join("detect.ps1").is_file());
        assert!(work.join("run").join("snapshot.ps1").is_file());
        let wsb = std::fs::read_to_string(&plan.wsb).unwrap();
        assert!(wsb.contains("<Networking>Disable</Networking>"));
        assert!(wsb.contains("<MemoryInMB>8192</MemoryInMB>"));
        assert!(wsb.contains("work &amp; co"));
        assert_eq!(wsb.matches("<ReadOnly>true</ReadOnly>").count(), 2);
        assert!(wsb.contains("<LogonCommand>"));
        assert!(!plan.config.contains("<LogonCommand>"));
        let steps: Vec<Step> = serde_json::from_str(
            &std::fs::read_to_string(work.join("run").join("steps.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(steps[1].kind, "Uninstall");
    }

    #[test]
    fn earlier_version_is_mapped_for_its_steps() {
        let tmp = tempfile::tempdir().unwrap();
        let make = |name: &str| {
            let r = tmp.path().join(name).join("PSADT");
            std::fs::create_dir_all(&r).unwrap();
            std::fs::write(r.join(LAUNCHER), b"").unwrap();
            let d = tmp.path().join(name).join("Detect.ps1");
            std::fs::write(&d, "'Installed'").unwrap();
            (r, d)
        };
        let (new, new_detect) = make("25.01");
        let (old, old_detect) = make("24.09");
        let steps = [
            Step::previous("Install", "Silent"),
            Step::new("Install", "Silent"),
        ];
        let work = tmp.path().join("work");
        let plan = prepare_sandbox(
            &new,
            Some(&new_detect),
            &steps,
            &work,
            Machine {
                networking: true,
                memory_mb: 6144,
                smart_app_control_off: true,
            },
            Some((&old, Some(&old_detect))),
            false,
            true,
        )
        .unwrap();
        assert!(work.join("previous").join(LAUNCHER).is_file());
        assert!(work.join("run").join("smart-app-control-off").is_file());
        assert!(work.join("run").join("as-user").is_file());
        assert!(plan.config.contains("<MemoryInMB>6144</MemoryInMB>"));
        assert!(plan.config.contains("<Networking>Default</Networking>"));
        assert!(work.join("run").join("detect-previous.ps1").is_file());
        assert!(
            plan.config
                .contains(r"<SandboxFolder>C:\adtwrap\previous</SandboxFolder>")
        );
        let written: Vec<Step> = serde_json::from_str(
            &std::fs::read_to_string(work.join("run").join("steps.json")).unwrap(),
        )
        .unwrap();
        assert!(written[0].previous && !written[1].previous);

        // Without an earlier version, steps that need one are refused.
        let e = prepare_sandbox(
            &new,
            None,
            &steps,
            &tmp.path().join("w2"),
            Machine::default(),
            None,
            false,
            false,
        );
        assert!(e.is_err());
    }

    #[test]
    fn results_written_by_windows_powershell_are_read() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("results.json"),
            "\u{feff}[{\"kind\":\"Install\",\"mode\":\"Silent\",\"exit_code\":3010,\"detection\":\"installed\"}]",
        )
        .unwrap();
        let r = read_results(tmp.path()).unwrap();
        assert_eq!(r[0].exit_code, 3010);
    }

    /// The generated script must at least parse in Windows PowerShell.
    #[test]
    fn run_script_parses() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("run.ps1");
        std::fs::write(&f, RUN_PS1).unwrap();
        let check = format!(
            "$e=$null; [void][System.Management.Automation.Language.Parser]::ParseFile('{}', [ref]$null, [ref]$e); $e.Count",
            f.display()
        );
        let out = adtwrap_process::powershell_command()
            .args(["-NoProfile", "-NonInteractive", "-Command", &check])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0");
    }

    /// The app of an MSIX is the one its manifest names, not the largest program in it.
    #[test]
    fn the_app_of_an_msix_is_read_from_its_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("Contoso.Notes_1.0.0.0_x64__8wekyb3d8bbwe");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(
            folder.join("AppxManifest.xml"),
            r#"<Package xmlns="urn:a" xmlns:uap="urn:b"><Applications>
<Application Id="Host" Executable="Host.exe"><uap:VisualElements AppListEntry="none" /></Application>
<Application Id="App" Executable="bin\Notes.exe"><uap:VisualElements DisplayName="Notes" /></Application>
</Applications></Package>"#,
        )
        .unwrap();
        let from = RUN_PS1.find("function Get-MsixApp").unwrap();
        let to = RUN_PS1.find("# What no one starts").unwrap();
        let script = format!(
            "{}\n$a = Get-MsixApp '{}'; \"$($a.Family)|$($a.Id)|$($a.Exe)\"\n\
             \"$(Get-MsixApp 'C:\\none')|$(Get-MsixFolder \"$env:ProgramFiles\\WindowsApps\\A_1\\b\\c.exe\")|$(Get-MsixFolder 'C:\\x\\c.exe')\"",
            &RUN_PS1[from..to],
            folder.display()
        );
        let file = tmp.path().join("t.ps1");
        std::fs::write(&file, script).unwrap();
        let out = adtwrap_process::powershell_command()
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&file)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(
            lines.len(),
            2,
            "{said} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            lines[0].starts_with("Contoso.Notes_8wekyb3d8bbwe|App|")
                && lines[0].ends_with(r"\bin\Notes.exe"),
            "{said}"
        );
        assert!(lines[1].ends_with(r"\WindowsApps\A_1|"), "{said}");
    }

    #[test]
    fn only_a_framework_is_listed_as_one() {
        let tmp = tempfile::tempdir().unwrap();
        for (folder, framework) in [("Ui", "true"), ("App", "false"), ("Bad", "</x>")] {
            let dir = tmp.path().join(folder);
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(
                dir.join("AppxManifest.xml"),
                format!(r#"<Package xmlns="urn:a"><Properties><Framework>{framework}</Framework></Properties></Package>"#),
            )
            .unwrap();
        }
        let from = RUN_PS1.find("function Get-MsixFrameworks").unwrap();
        let to = RUN_PS1.find("# Footprint: with snapshot.ps1").unwrap();
        let file = tmp.path().join("t.ps1");
        std::fs::write(
            &file,
            format!(
                "{}\nGet-MsixFrameworks '{}'",
                &RUN_PS1[from..to],
                tmp.path().display()
            ),
        )
        .unwrap();
        let out = adtwrap_process::powershell_command()
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&file)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "Ui");
    }

    /// Windows PowerShell reads a script without a byte order mark in the computer's own code
    /// page: any other letter would come out garbled in what the script says.
    #[test]
    fn the_sandbox_scripts_are_plain_ascii() {
        for (name, script) in [("run.ps1", RUN_PS1), ("snapshot.ps1", SNAPSHOT_PS1)] {
            let odd = script.lines().position(|l| !l.is_ascii());
            assert_eq!(odd.map(|n| n + 1), None, "{name}, line");
        }
    }

    #[test]
    fn a_shortcut_that_uninstalls_is_not_the_app() {
        let tmp = tempfile::tempdir().unwrap();
        let from = RUN_PS1.find("$skip = '").unwrap();
        let to = RUN_PS1
            .find("# The files a difference from the start says")
            .unwrap();
        for exe in ["app.exe", "remover.exe", "RevoUnin.exe"] {
            std::fs::write(tmp.path().join(exe), "").unwrap();
        }
        let file = tmp.path().join("t.ps1");
        let calls = r#"
$sh = New-Object -ComObject WScript.Shell
function Add-Link($Name, $Target) {
    $l = $sh.CreateShortcut("$PSScriptRoot\$Name.lnk"); $l.TargetPath = $Target; $l.Save()
    "$PSScriptRoot\$Name.lnk"
}
$links = @(
    (Add-Link 'App weg' "$env:SystemRoot\System32\msiexec.exe"),
    (Add-Link 'Uninstall App' "$PSScriptRoot\remover.exe"),
    (Add-Link 'App' "$PSScriptRoot\app.exe"),
    (Add-Link 'Revo Uninstaller' "$PSScriptRoot\RevoUnin.exe"))
Get-ShortcutTargets $links | ForEach-Object { Split-Path -Leaf $_ }"#;
        std::fs::write(&file, format!("{}\n{calls}", &RUN_PS1[from..to])).unwrap();
        let out = adtwrap_process::powershell_command()
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&file)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        let lines: Vec<&str> = said.lines().collect();
        // `RevoUnin.exe` has "unin" only: the app by its shortcut's name is kept.
        assert_eq!(lines, ["app.exe", "RevoUnin.exe"]);
    }

    #[test]
    fn a_deferred_install_says_nothing_about_the_processes_to_close() {
        let tmp = tempfile::tempdir().unwrap();
        let from = RUN_PS1.find("$deferred = 1602").unwrap();
        let to = RUN_PS1.find("# The processes of a program;").unwrap();
        let file = tmp.path().join("t.ps1");
        let calls = "Get-CloseDetail 'a.exe' 2 1 1602\nGet-CloseDetail 'a.exe' 2 1 0\n\
                     Get-CloseDetail 'a.exe' 2 0 0\nGet-CloseDetail 'a.exe' 0 0 1602";
        std::fs::write(&file, format!("{}\n{calls}", &RUN_PS1[from..to])).unwrap();
        let out = adtwrap_process::powershell_command()
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&file)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(lines.len(), 4, "{said}");
        assert!(lines[0].contains("deferred") && !lines[0].contains("processes to close"));
        assert!(lines[1].contains("add it to the processes to close"));
        assert!(lines[2].contains("the step closed it"));
        assert!(lines[3].contains("did not stay running"));
    }

    /// A stand-in launcher: `whoami.exe` rejects the arguments, so the run must report its
    /// non-zero exit code rather than fail.
    #[test]
    fn local_run_reports_the_exit_code() {
        let Some(whoami) = std::env::var_os("SystemRoot")
            .map(|r| PathBuf::from(r).join(r"System32\whoami.exe"))
            .filter(|p| p.is_file())
        else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        std::fs::copy(&whoami, tmp.path().join(LAUNCHER)).unwrap();
        let detect = tmp.path().join("Detect.ps1");
        std::fs::write(&detect, "exit 0").unwrap();
        let mut lines = Vec::new();
        let r = run_local(
            tmp.path(),
            Some(&detect),
            &[Step::new("Install", "Silent")],
            tmp.path(),
            &mut |l| lines.push(l.to_string()),
        )
        .unwrap();
        assert_ne!(r[0].exit_code, 0);
        assert_eq!(r[0].detection, "not installed");
        assert!(lines.iter().any(|l| l.contains("exit code")));
    }
}
