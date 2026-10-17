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
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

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
}

impl Step {
    pub fn new(kind: &str, mode: &str) -> Self {
        Self {
            kind: kind.into(),
            mode: mode.into(),
            previous: false,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
        });
    }
    Ok(out)
}

fn powershell() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
}

/// Runs a detection script the way Intune does: installed when it writes something to
/// standard output and exits 0.
pub fn detect(script: &Path) -> Result<String> {
    let out = Command::new(powershell())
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
}

impl Tail {
    fn new(dir: &Path, since: SystemTime) -> Self {
        Self {
            dir: dir.into(),
            // Timestamps on network shares and FAT drift; allow a little.
            since: since - Duration::from_secs(2),
            read: BTreeMap::new(),
            partial: BTreeMap::new(),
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
            if file.read_to_end(&mut buf).is_err() {
                continue;
            }
            self.read.insert(f.clone(), from + buf.len() as u64);
            let text = decode(&buf);
            let mut pending = self.partial.remove(&f).unwrap_or_default();
            pending.push_str(&text);
            let mut lines: Vec<&str> = pending.split('\n').collect();
            let rest = lines.pop().unwrap_or_default().to_string();
            for line in lines {
                let line = line.trim_end_matches('\r');
                if !line.is_empty() {
                    log(&clean(line));
                }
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

/// Whether a Windows Sandbox is running; Windows allows only one.
pub fn sandbox_running() -> bool {
    Command::new("tasklist.exe")
        .args(["/FI", "IMAGENAME eq WindowsSandboxRemoteSession.exe", "/NH"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("WindowsSandboxRemoteSession"))
        .unwrap_or(false)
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

/// How to run a prepared sandbox.
#[derive(Debug, Clone, Copy, Default)]
pub struct SandboxOptions {
    /// Leave the sandbox running after the steps.
    pub keep_open: bool,
    /// Show the sandbox window (needed to see dialogs in an interactive run).
    pub show: bool,
}

pub const RUN_PS1: &str = include_str!("run.ps1");

const RUN_COMMAND: &str =
    r"powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\adtwrap\run\run.ps1";

/// Lays out a sandbox run in `work`, which must not exist yet. `previous` is an earlier
/// version's release folder and detection script, mapped for steps marked `previous`.
pub fn prepare_sandbox(
    release: &Path,
    detection_script: Option<&Path>,
    steps: &[Step],
    work: &Path,
    networking: bool,
    previous: Option<(&Path, Option<&Path>)>,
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
    write(
        &run.join("run.ps1"),
        &RUN_PS1.replace('\n', "\r\n").replace("\r\r\n", "\r\n"),
    )?;
    write(
        &run.join("steps.json"),
        &serde_json::to_string_pretty(steps).expect("steps serialise"),
    )?;
    if let Some(d) = detection_script {
        std::fs::copy(d, run.join("detect.ps1")).map_err(io(d))?;
    }
    let previous_dir = match previous {
        Some((rel, detect)) => {
            if !rel.join(LAUNCHER).is_file() {
                return Err(Error::NotBuilt(rel.join(LAUNCHER)));
            }
            let dir = work.join("previous");
            copy_tree(rel, &dir)?;
            if let Some(d) = detect {
                std::fs::copy(d, run.join("detect-previous.ps1")).map_err(io(d))?;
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
    write(&wsb, &wsb_xml(&package, &run, &out, p, networking, true))?;
    Ok(SandboxPlan {
        work: work.into(),
        wsb,
        config: wsb_xml(&package, &run, &out, p, networking, false),
        run,
        out,
    })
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
/// no network unless asked for, an earlier version read-only when given, and, with `logon`,
/// `run.ps1` started at logon.
pub fn wsb_xml(
    package: &Path,
    run: &Path,
    out: &Path,
    previous: Option<&Path>,
    networking: bool,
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
        "<Configuration>\r\n  <Networking>{}</Networking>\r\n  <ClipboardRedirection>Disable</ClipboardRedirection>\r\n  <PrinterRedirection>Disable</PrinterRedirection>\r\n  <MappedFolders>\r\n{}{}{}{}  </MappedFolders>\r\n{logon}</Configuration>\r\n",
        if networking { "Default" } else { "Disable" },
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
    let out = Command::new(cli)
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
/// deployment does) and the sandbox is stopped from outside afterwards. Without it, the
/// sandbox window runs `run.ps1` at logon and shuts itself down.
pub fn run_sandbox(
    plan: &SandboxPlan,
    opts: SandboxOptions,
    timeout: Duration,
    log: Log<'_>,
) -> Result<Vec<StepResult>> {
    let exe = sandbox_exe().ok_or(Error::NoSandbox)?;
    if sandbox_running() {
        return Err(Error::Other(
            "a Windows Sandbox is already open; close it first (Windows runs one at a time)".into(),
        ));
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
        return follow_sandbox(plan, timeout, log);
    };

    log("adtwrap: starting Windows Sandbox");
    let started = wsb(&cli, &["start", "--config", &plan.config])?;
    let id = started
        .get("Id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| Error::Other(format!("wsb start gave no id: {started}")))?
        .to_string();
    let result = (|| {
        if opts.show {
            Command::new(&cli)
                .args(["connect", "--id", &id])
                .spawn()
                .map_err(io(&cli))?;
            // Dialogs need the user's session; wait until it has logged on.
            log("adtwrap: waiting for the sandbox desktop");
            let start = Instant::now();
            while wsb(
                &cli,
                &[
                    "exec",
                    "--id",
                    &id,
                    "-c",
                    "cmd.exe /c exit 0",
                    "-r",
                    "ExistingLogin",
                ],
            )
            .is_err()
            {
                if start.elapsed() > Duration::from_secs(300) {
                    return Err(Error::Other("the sandbox desktop did not come up".into()));
                }
                std::thread::sleep(Duration::from_secs(3));
            }
        }
        // The sandbox may still be booting: retry until the command is accepted.
        let start = Instant::now();
        let mut runner = loop {
            let mut child = Command::new(&cli)
                .args([
                    "exec",
                    "--id",
                    &id,
                    "-c",
                    RUN_COMMAND,
                    "-r",
                    "System",
                    "--raw",
                ])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(io(&cli))?;
            std::thread::sleep(Duration::from_secs(5));
            match child.try_wait().map_err(io(&cli))? {
                Some(s) if !s.success() && !plan.out.join("transcript.log").exists() => {
                    if start.elapsed() > Duration::from_secs(300) {
                        return Err(Error::Other("the sandbox did not accept the run".into()));
                    }
                }
                _ => break child,
            }
        };
        log("adtwrap: running the steps as SYSTEM");
        let results = follow_sandbox(plan, timeout, log);
        let _ = runner.wait();
        results
    })();
    if !opts.keep_open {
        let _ = wsb(&cli, &["stop", "--id", &id]);
        log("adtwrap: Windows Sandbox closed");
    }
    result
}

/// Reads a sandbox run's output folder until `done` appears (or the time runs out).
pub fn follow_sandbox(
    plan: &SandboxPlan,
    timeout: Duration,
    log: Log<'_>,
) -> Result<Vec<StepResult>> {
    let start = Instant::now();
    let since = SystemTime::now() - Duration::from_secs(3600);
    let mut transcript = Tail::new(&plan.out, since);
    let mut logs = Tail::new(&plan.out.join("logs"), since);
    loop {
        transcript.poll(log);
        logs.poll(log);
        if plan.out.join("done").is_file() {
            transcript.poll(log);
            logs.poll(log);
            return read_results(&plan.out);
        }
        if start.elapsed() > timeout {
            return Err(Error::Timeout(timeout.as_secs() / 60));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

pub fn read_results(out: &Path) -> Result<Vec<StepResult>> {
    let path = out.join("results.json");
    let text = std::fs::read_to_string(&path).map_err(io(&path))?;
    // Windows PowerShell writes a BOM.
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text).map_err(|e| Error::Other(format!("{}: {e}", path.display())))
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    for entry in walkdir::WalkDir::new(from) {
        let entry = entry.map_err(|e| Error::Other(e.to_string()))?;
        let rel = entry.path().strip_prefix(from).expect("inside the tree");
        let dest = to.join(rel);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&dest).map_err(io(&dest))?;
        } else {
            std::fs::copy(entry.path(), &dest).map_err(io(&dest))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
            false,
            None,
        )
        .unwrap();
        assert!(work.join("package").join("Files").join("a.msi").is_file());
        assert!(work.join("run").join("detect.ps1").is_file());
        let wsb = std::fs::read_to_string(&plan.wsb).unwrap();
        assert!(wsb.contains("<Networking>Disable</Networking>"));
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
            false,
            Some((&old, Some(&old_detect))),
        )
        .unwrap();
        assert!(work.join("previous").join(LAUNCHER).is_file());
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
        let e = prepare_sandbox(&new, None, &steps, &tmp.path().join("w2"), false, None);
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
        let out = Command::new(powershell())
            .args(["-NoProfile", "-NonInteractive", "-Command", &check])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0");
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
