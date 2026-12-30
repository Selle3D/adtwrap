//! Test runs of a built package, recorded in `Documentation\test-runs.json` and shown in the
//! packaging report.

use std::path::{Path, PathBuf};
use std::time::Duration;

use adtwrap_core::ProjectDir;
use adtwrap_gen::docs::{self, CheckResult, DocsInfo, TestRun};
use adtwrap_runner::footprint::{self, Ignore};
use adtwrap_runner::{Step, StepResult};
use adtwrap_types::footprint::{DetectionSuggestion, Footprint, UninstallEntry, Verdict};
use adtwrap_types::{DetectionRule, ParamValue, ProcessToClose, Project};
use adtwrap_workspace::{Company, PackagePath, Settings};
use serde::{Deserialize, Serialize};

use crate::build::{REPORT_INFO, config_value, read_tests, write_inside};
use crate::{Env, Error, Log, Result, io};

pub use adtwrap_workspace::package::TEST_RUNS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    /// This machine, with the toolkit asking for elevation.
    Local,
    /// A fresh Windows Sandbox.
    Sandbox,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestOptions {
    pub place: Place,
    pub steps: Vec<Step>,
    /// Sandbox only: give it network access (off by default).
    #[serde(default)]
    pub networking: bool,
    /// Sandbox only: leave it open after the run to look around (it closes by default).
    #[serde(default)]
    pub keep_open: bool,
    /// Sandbox only: an earlier built version of the same app (its version folder) to
    /// install first, so the run shows whether this version replaces it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    /// Sandbox only: record what every step changes, and fail an uninstall that leaves
    /// something behind (on unless turned off).
    #[serde(default = "yes")]
    pub footprint: bool,
    /// Sandbox only: scenarios to check besides the steps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Check>,
    /// Sandbox only: install the package's prerequisites before the first step (on unless
    /// turned off). The package keeps them on purpose, so an uninstall is then judged
    /// without them; off, the run shows the package install them itself.
    #[serde(default = "yes")]
    pub prerequisites_first: bool,
}

fn yes() -> bool {
    true
}

/// A scenario a sandbox run can check besides installing and uninstalling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    /// Uninstall before anything is installed: exit code 0 or 1605, no error, no hang.
    UninstallMissing,
    /// Install a second time over the installed copy: succeeds and loses nothing.
    Reinstall,
    /// Remove the app's main program, repair, and expect it back.
    Repair,
    /// Start the app on the sandbox desktop and expect it to keep running (with a
    /// screenshot).
    Launch,
    /// Start the app, then install again: the install closes it.
    CloseRunning,
    /// Run the per-user part's Active Setup entry again as the signed-in user, as at a
    /// new logon: it succeeds and writes the receipt.
    NewLogon,
}

impl Check {
    pub fn name(self) -> &'static str {
        match self {
            Self::UninstallMissing => "uninstall_missing",
            Self::Reinstall => "reinstall",
            Self::Repair => "repair",
            Self::Launch => "launch",
            Self::CloseRunning => "close_running",
            Self::NewLogon => "new_logon",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        [
            Self::UninstallMissing,
            Self::Reinstall,
            Self::Repair,
            Self::Launch,
            Self::CloseRunning,
            Self::NewLogon,
        ]
        .into_iter()
        .find(|c| c.name() == name)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::UninstallMissing => "Uninstall when nothing is installed",
            Self::Reinstall => "Install over an installed copy",
            Self::Repair => "Repair puts a removed program back",
            Self::Launch => "The app starts",
            Self::CloseRunning => "Install closes the running app",
            Self::NewLogon => "A new logon gets the per-user part",
        }
    }

    /// The step that makes the check.
    fn step(self, mode: &str) -> Step {
        let kind = match self {
            Self::UninstallMissing => "Uninstall",
            Self::Reinstall | Self::CloseRunning => "Install",
            Self::Repair => "Repair",
            Self::Launch => "Launch",
            Self::NewLogon => "NewLogon",
        };
        Step::checked(kind, mode, self.name())
    }

    /// Whether it needs the sandbox desktop (it starts the app there).
    fn needs_desktop(self) -> bool {
        matches!(self, Self::Launch | Self::CloseRunning | Self::NewLogon)
    }

    /// Whether it needs the footprint (to find the app's main program).
    fn needs_footprint(self) -> bool {
        matches!(self, Self::Repair | Self::Launch | Self::CloseRunning)
    }
}

/// The steps with the checks put in: an uninstall of nothing first; the others right after
/// this version's first install, in a fixed order.
pub(crate) fn with_checks(steps: &[Step], checks: &[Check], footprint: bool) -> Result<Vec<Step>> {
    let mut out = steps.to_vec();
    if checks.is_empty() {
        return Ok(out);
    }
    if let Some(c) = checks.iter().find(|c| c.needs_footprint() && !footprint) {
        return Err(Error::Other(format!(
            "\"{}\" needs \"Check for leftovers\": it finds the app's program in what the install added",
            c.title()
        )));
    }
    let mode = steps
        .first()
        .map_or("Silent", |s| s.mode.as_str())
        .to_string();
    let order = [
        Check::Reinstall,
        Check::Repair,
        Check::Launch,
        Check::CloseRunning,
        Check::NewLogon,
    ];
    let after: Vec<Step> = order
        .into_iter()
        .filter(|c| checks.contains(c))
        .map(|c| c.step(&mode))
        .collect();
    if !after.is_empty() {
        let at = out
            .iter()
            .position(|s| !s.previous && s.kind.eq_ignore_ascii_case("Install"))
            .ok_or_else(|| {
                Error::Other(
                    "these checks need an Install step: choose \"Install, then uninstall\"".into(),
                )
            })?;
        out.splice(at + 1..at + 1, after);
    }
    if checks.contains(&Check::UninstallMissing) {
        out.insert(0, Check::UninstallMissing.step(&mode));
    }
    Ok(out)
}

/// A check's outcome: the sandbox's own finding, or judged here from the exit code and
/// the footprint.
fn judge_check(r: &StepResult, footprint: Option<&Footprint>) -> Option<CheckResult> {
    let check = Check::parse(r.check.as_deref()?)?;
    let ok_exit = matches!(r.exit_code, 0 | 1641 | 3010);
    let (passed, detail) = match check {
        Check::UninstallMissing => {
            let passed = matches!(r.exit_code, 0 | 1605);
            let detail = if passed {
                format!("exit code {}: nothing to remove, no error", r.exit_code)
            } else {
                format!("exit code {} although nothing was installed", r.exit_code)
            };
            (passed, detail)
        }
        Check::Reinstall => {
            let lost = footprint.map_or(0, |f| {
                f.lines
                    .iter()
                    .filter(|l| l.change == adtwrap_types::footprint::Change::Removed)
                    .count()
            });
            match (ok_exit, lost) {
                (false, _) => (
                    false,
                    format!("the second install ended with exit code {}", r.exit_code),
                ),
                (true, 0) => (
                    true,
                    "the second install succeeded and removed nothing".into(),
                ),
                (true, n) => (
                    false,
                    format!("the second install removed {n} entries; see its footprint"),
                ),
            }
        }
        Check::Repair | Check::Launch | Check::CloseRunning | Check::NewLogon => {
            // Starting the app and a new logon deploy nothing; their own finding decides.
            let own = matches!(check, Check::Launch | Check::NewLogon);
            let passed = r.check_passed.unwrap_or(false) && (own || ok_exit);
            let mut detail = r.check_detail.clone().unwrap_or_else(|| "no result".into());
            if !own && !ok_exit {
                detail = format!("exit code {}; {detail}", r.exit_code);
            }
            (passed, detail)
        }
    };
    Some(CheckResult {
        name: check.title().into(),
        passed,
        detail,
    })
}

/// How long a sandbox run may take, boot included.
const SANDBOX_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// The package a test runs: its project, folders, release and detection script.
pub(crate) struct Target {
    pub pd: ProjectDir,
    pub package: PackagePath,
    pub release: PathBuf,
    pub detect: Option<PathBuf>,
}

impl Target {
    pub fn open(company: &Company, project_dir: &Path, log: Log<'_>) -> Result<Self> {
        let pd = ProjectDir::open(project_dir)?;
        let package = PackagePath::from_project_dir(&company.root, &pd.root).ok_or_else(|| {
            Error::Other(format!(
                "{} is not a Project folder inside {}",
                pd.root.display(),
                company.root.display()
            ))
        })?;
        let release = package.release_psadt();
        let detect = detection_script(&package);
        if detect.is_none() {
            log("adtwrap: no detection script in Release\\Detection; detection is not checked");
        }
        Ok(Self {
            pd,
            package,
            release,
            detect,
        })
    }

    /// An earlier built version of the same app: its release and detection script.
    pub fn earlier(&self, version: &str) -> Result<(PathBuf, Option<PathBuf>)> {
        let p = PackagePath {
            version: version.to_string(),
            ..self.package.clone()
        };
        if p.version == self.package.version {
            return Err(Error::Other("the earlier version is this version".into()));
        }
        let rel = p.release_psadt();
        if !rel.join(adtwrap_runner::LAUNCHER).is_file() {
            return Err(Error::Other(format!(
                "{version} has not been built; build it first to install it before this version"
            )));
        }
        Ok((rel, detection_script(&p)))
    }

    /// Lays out a sandbox folder for this package under the sandbox root.
    pub fn prepare_sandbox(
        &self,
        settings: &Settings,
        steps: &[Step],
        earlier: Option<&(PathBuf, Option<PathBuf>)>,
        (networking, footprint): (bool, bool),
        env: &Env,
        log: Log<'_>,
    ) -> Result<adtwrap_runner::SandboxPlan> {
        if adtwrap_runner::sandbox_exe().is_none() {
            return Err(adtwrap_runner::Error::NoSandbox.into());
        }
        let name = adtwrap_gen::package_name("{name}_{version}", &self.pd.project.app);
        let root = sandbox_root(settings)?;
        prune_sandbox_runs(&root, SANDBOX_RUNS_KEPT, SANDBOX_RUN_AGE);
        let work = root.join(format!("{name}-{}", env.epoch));
        let plan = adtwrap_runner::prepare_sandbox(
            &self.release,
            self.detect.as_deref(),
            steps,
            &work,
            adtwrap_runner::Machine {
                networking,
                // Windows Sandbox does not start with less.
                memory_mb: settings.sandbox.memory_mb.max(2048),
                smart_app_control_off: settings.sandbox.smart_app_control_off,
            },
            earlier.map(|(r, d)| (r.as_path(), d.as_deref())),
            footprint,
            !self.pd.project.deployment.install_as.is_system(),
        )?;
        log(&format!(
            "adtwrap: sandbox files in {}",
            plan.work.display()
        ));
        Ok(plan)
    }

    /// Adds runs to `Documentation\test-runs.json` and rewrites the report.
    pub fn record(&self, runs: &[TestRun]) -> Result<()> {
        record(&self.package, runs)?;
        // How the last test went is in the index.
        crate::new::update_index_at(&self.package.root, &self.package);
        refresh_report(&self.pd, &self.package)
    }
}

/// How a run is dated in the record: `2026-10-17 10:00`.
pub(crate) fn when(env: &Env) -> String {
    env.datetime
        .get(..16)
        .unwrap_or(&env.datetime)
        .replace('T', " ")
}

/// A step's result as recorded: an earlier version named, its footprint read from `out`
/// (the sandbox output folder of the run or session step).
pub(crate) struct Recording<'a> {
    /// The earlier version's name, for steps that ran it.
    pub earlier: Option<&'a str>,
    pub when: &'a str,
    pub place: &'a str,
    /// The sandbox output folder of the run or session step.
    pub out: Option<&'a Path>,
    pub ignore: &'a Ignore,
    /// The package's `Documentation` folder; screenshots are copied there.
    pub docs: &'a Path,
}

pub(crate) fn to_run(r: StepResult, rec: &Recording<'_>, log: Log<'_>) -> TestRun {
    let (footprint, suggestions, uninstall_entries) = match rec
        .out
        .filter(|_| r.footprint)
        .and_then(|out| step_footprint(out, &r, rec.ignore))
    {
        Some((f, s, u)) => (Some(f), s, u),
        None => (None, Vec::new(), Vec::new()),
    };
    let check = judge_check(&r, footprint.as_ref());
    if let Some(c) = &check {
        log(&format!(
            "adtwrap: {}: {} ({})",
            c.name,
            if c.passed { "passed" } else { "FAILED" },
            c.detail
        ));
    }
    let screenshot = rec
        .out
        .and_then(|out| adtwrap_runner::open_screenshot(out, &r))
        .and_then(|from| keep_screenshot(from, rec, r.number));
    let earlier = rec.earlier.unwrap_or("earlier version");
    // As for the suggestions: what a first install of this version added.
    let programs = if first_install(&r) {
        r.programs
    } else {
        Vec::new()
    };
    let kind = if r.previous {
        format!("{} {earlier} (earlier version)", r.kind)
    } else {
        r.kind
    };
    let detection = match &r.previous_detection {
        // A rule that accepts the earlier version "or later" matches this version too:
        // that says nothing about whether the earlier one is still there.
        Some(d) if d == "installed" && r.detection == "installed" => format!(
            "{}; {earlier}'s detection matches as well (a rule for that version or later does)",
            r.detection
        ),
        Some(d) => format!("{}; {earlier} {d}", r.detection),
        None => r.detection,
    };
    if let Some(fp) = &footprint {
        log(&footprint_summary(&kind, fp));
    }
    TestRun {
        when: rec.when.into(),
        place: rec.place.into(),
        kind,
        mode: r.mode,
        exit_code: r.exit_code,
        detection,
        seconds: r.seconds,
        footprint,
        check,
        screenshot,
        suggestions,
        uninstall_entries,
        programs,
        logs: None,
    }
}

/// Copies a screenshot from the sandbox output into `Documentation\screenshots`, named by
/// the run's time and the step; the path returned is relative to `Documentation`. It is read
/// from the file already opened: a path into the sandbox output could lead elsewhere by now.
/// The sandbox may have put anything there: only a PNG no larger than a picture of a screen
/// is kept.
fn keep_screenshot(from: std::fs::File, rec: &Recording<'_>, number: u32) -> Option<String> {
    use std::io::{Read as _, Write as _};
    let mut png = Vec::new();
    from.take(MAX_SCREENSHOT + 1).read_to_end(&mut png).ok()?;
    if png.len() as u64 > MAX_SCREENSHOT || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let stamp: String = rec.when.chars().filter(char::is_ascii_digit).collect();
    let (mut to, rel) = new_document(
        rec.docs,
        "screenshots",
        &format!("test-{stamp}-{number}"),
        "png",
    )
    .ok()?;
    to.write_all(&png).ok()?;
    Some(rel)
}

/// Most a screenshot may hold.
const MAX_SCREENSHOT: u64 = 32 << 20;

/// Makes the file `<folder>\<name>.<extension>` in `docs` (the package's `Documentation`),
/// else `<name>-2`, `-3`, ...: what is there already is left alone. Returns it and its path
/// relative to `docs`. Others can write in the folder, so no link in it is followed.
fn new_document(
    docs: &Path,
    folder: &str,
    name: &str,
    extension: &str,
) -> Result<(std::fs::File, String)> {
    let inside = adtwrap_core::Inside::new(docs.parent().unwrap_or(docs));
    let dir = docs.join(folder);
    inside.create_dir_all(&dir).map_err(io(&dir))?;
    for n in 1..1000 {
        let file = if n == 1 {
            format!("{name}.{extension}")
        } else {
            format!("{name}-{n}.{extension}")
        };
        match inside.create_new(&dir.join(&file)) {
            Ok(f) => return Ok((f, format!("{folder}/{file}"))),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io(dir.join(&file))(e)),
        }
    }
    Err(Error::Other(format!(
        "too many files named {name} in {}",
        dir.display()
    )))
}

/// The folder in `Documentation` that keeps each sandbox run's logs.
pub const TEST_LOGS: &str = "test-logs";

/// What goes into a run's log zip at most. The tested installer writes the logs, and the zip
/// lies on the team's share.
#[derive(Clone, Copy)]
struct LogLimits {
    /// Of one log, its end: that is where a failure is.
    file: u64,
    total: u64,
    files: usize,
}

const LOG_LIMITS: LogLimits = LogLimits {
    file: 100 << 20,
    total: 500 << 20,
    files: 500,
};

/// Zips what a sandbox run logged (the toolkit's and Windows Installer's logs, the
/// transcript and the step results) from its `out` folder to
/// `docs\test-logs\test-<stamp>.zip`; two runs in the same minute keep their own. The
/// snapshots stay out, and so does what is over `limits`, which `left-out.txt` in the zip
/// then says. Returns the zip's path relative to `docs` and how many files went in; with
/// none, nothing is written.
fn collect_logs(
    out: &Path,
    docs: &Path,
    stamp: &str,
    limits: LogLimits,
) -> Result<Option<(String, usize)>> {
    use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
    let mut files: Vec<PathBuf> = ["transcript.log", "results.json", "log-dirs.txt"]
        .iter()
        .map(|f| out.join(f))
        .filter(|f| f.is_file())
        .collect();
    files.extend(
        walkdir::WalkDir::new(out.join("logs"))
            .into_iter()
            .filter_map(std::result::Result::ok)
            .filter(|e| e.file_type().is_file())
            .map(walkdir::DirEntry::into_path),
    );
    if files.is_empty() {
        return Ok(None);
    }
    files.sort();
    let source = adtwrap_core::Inside::new(out);
    let (file, rel) = new_document(docs, TEST_LOGS, &format!("test-{stamp}"), "zip")?;
    let dest = &docs.join(&rel);
    let mut z = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let zip_err = |e: zip::result::ZipError| Error::Other(format!("{}: {e}", dest.display()));
    let (mut taken, mut total, mut left_out) = (0, 0, Vec::new());
    for f in &files {
        let name = f
            .strip_prefix(out)
            .unwrap_or(f)
            .to_string_lossy()
            .replace('\\', "/");
        // Streamed: a verbose MSI log can be hundreds of MB.
        let mut from = source.open(f).map_err(io(f))?;
        let size = from.metadata().map_err(io(f))?.len();
        let take = size.min(limits.file).min(limits.total - total);
        if taken == limits.files || (take == 0 && size > 0) {
            left_out.push(format!("{name}: left out ({size} bytes)"));
            continue;
        }
        if take < size {
            // On an even byte, so that UTF-16 text stays readable.
            from.seek(SeekFrom::Start((size - take).next_multiple_of(2)))
                .map_err(io(f))?;
            left_out.push(format!("{name}: only the end of its {size} bytes"));
        }
        z.start_file(name, opts).map_err(zip_err)?;
        std::io::copy(&mut from.take(take), &mut z).map_err(io(f))?;
        total += take;
        taken += 1;
    }
    if !left_out.is_empty() {
        let more = left_out.len().saturating_sub(1000);
        left_out.truncate(1000);
        if more > 0 {
            left_out.push(format!("and {more} more"));
        }
        z.start_file("left-out.txt", opts).map_err(zip_err)?;
        z.write_all(left_out.join("\r\n").as_bytes())
            .map_err(io(dest))?;
    }
    z.finish().map_err(zip_err)?.flush().map_err(io(dest))?;
    Ok(Some((rel, taken)))
}

/// The folder a test on this computer follows the logs in. It comes from files on the share,
/// and looking at a folder on a server signs in there, so only a folder on a drive of this
/// computer is followed.
fn followed_logs(configured: Option<String>, log: Log<'_>) -> PathBuf {
    let default = PathBuf::from(r"C:\Windows\Logs\Software");
    let Some(dir) = configured else {
        return default;
    };
    let on_drive = {
        let mut c = dir.chars();
        c.next().is_some_and(|c| c.is_ascii_alphabetic())
            && c.next() == Some(':')
            && matches!(c.next(), Some('\\' | '/'))
    };
    if on_drive && adtwrap_types::relpath::relative_path_problem(&dir[3..]).is_none() {
        return dir.into();
    }
    log(
        "adtwrap: the log folder is not a folder on a drive of this computer, so its logs are not shown here",
    );
    default
}

/// Runs the steps against `Release\PSADT`, records them and refreshes the report.
/// Setting `cancel` stops a run in Windows Sandbox; nothing is recorded then. A run on this
/// machine is never broken off halfway.
pub fn test(
    settings: &Settings,
    company: &Company,
    project_dir: &Path,
    opts: &TestOptions,
    env: &Env,
    cancel: &std::sync::atomic::AtomicBool,
    log: Log<'_>,
) -> Result<Vec<TestRun>> {
    let t = Target::open(company, project_dir, log)?;
    let lock = crate::hold(&t.pd.root, env)?;
    let ignore = footprint_ignore(company, &t.pd.project);
    if opts.previous.is_some() && opts.place == Place::Local {
        return Err(Error::Other(
            "an earlier version can only be installed first in Windows Sandbox".into(),
        ));
    }
    let mut previous_version: Option<String> = None;
    let mut out_dir: Option<PathBuf> = None;
    let (results, place) = match opts.place {
        Place::Local => {
            let log_dir = followed_logs(
                config_value(company, &t.pd.project, "Toolkit", "LogPath"),
                log,
            );
            // The share may be written by others: what runs elevated here is a private copy
            // checked against the build's manifest, as a publish does. Whoever changes a file
            // can change the manifest too, so the build is also made again and compared.
            let dir = crate::publish::private_dir("adtwrap-test-")?;
            let (release, detect, manifest) = if t.detect.is_some() {
                let c = crate::publish::checked_release(
                    company,
                    &t.pd.project,
                    &t.package,
                    env,
                    dir.path(),
                )?;
                (c.content, Some(c.detection), c.manifest)
            } else {
                let content = dir.path().join("PSADT");
                let manifest = crate::publish::BuiltManifest::read(&t.package)?;
                crate::publish::copy_checked(
                    &t.release,
                    &manifest,
                    &content,
                    crate::sign::enabled(company),
                )?;
                (content, None, manifest)
            };
            log("adtwrap: comparing the build with what the project gives");
            crate::review::compare(
                settings,
                company,
                &t.pd,
                &t.package,
                &manifest,
                env,
                crate::review::For::LocalTest,
            )?;
            let r =
                adtwrap_runner::run_local(&release, detect.as_deref(), &opts.steps, &log_dir, log)?;
            (r, "this machine")
        }
        Place::Sandbox => {
            if crate::session::session_status(settings).is_some_and(|s| s.alive) {
                return Err(Error::Other(
                    "a sandbox session is running; end it first (Windows runs one sandbox at a time)"
                        .into(),
                ));
            }
            let mut steps = with_checks(&opts.steps, &opts.checks, opts.footprint)?;
            let earlier = match opts.previous.as_deref().filter(|v| !v.trim().is_empty()) {
                Some(v) => {
                    let e = t.earlier(v)?;
                    let mode = steps
                        .first()
                        .map_or("Silent".to_string(), |s| s.mode.clone());
                    steps.insert(0, Step::previous("Install", &mode));
                    log(&format!("adtwrap: {v} is installed first"));
                    previous_version = Some(v.to_string());
                    Some(e)
                }
                None => None,
            };
            let plan = t.prepare_sandbox(
                settings,
                &steps,
                earlier.as_ref(),
                (opts.networking, opts.footprint),
                env,
                log,
            )?;
            if opts.prerequisites_first
                && let Some(script) = adtwrap_gen::prereq::install_script(
                    &t.pd.project,
                    adtwrap_gen::prereq::SANDBOX_FILES,
                )
            {
                let path = plan.run.join(adtwrap_runner::PREREQUISITES_PS1);
                std::fs::write(&path, script).map_err(crate::io(&path))?;
                log(
                    "adtwrap: the prerequisites are installed before the first step, so an uninstall is judged without them",
                );
            }
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(Error::Other("cancelled".into()));
            }
            // Dialogs need the sandbox desktop, and so do starting the app, a package that
            // installs for the user and one with a per-user part (someone has to be signed
            // in for it to reach); a silent run does not.
            let show = opts
                .steps
                .iter()
                .any(|s| !s.mode.eq_ignore_ascii_case("Silent"))
                || opts.checks.iter().any(|c| c.needs_desktop())
                || !t.pd.project.deployment.install_as.is_system()
                || t.pd.project.per_user.is_active();
            let r = adtwrap_runner::run_sandbox(
                &plan,
                adtwrap_runner::SandboxOptions {
                    keep_open: opts.keep_open,
                    show,
                },
                SANDBOX_TIMEOUT,
                cancel,
                log,
            )?;
            out_dir = Some(plan.out.clone());
            (r, "Windows Sandbox")
        }
    };

    if opts.place == Place::Local && !opts.checks.is_empty() {
        log("adtwrap: the extra checks run in Windows Sandbox only; skipped");
    }
    let when = when(env);
    let docs = t.package.documentation();
    let rec = Recording {
        earlier: previous_version.as_deref(),
        when: &when,
        place,
        out: out_dir.as_deref(),
        ignore: &ignore,
        docs: &docs,
    };
    let mut runs: Vec<TestRun> = results.into_iter().map(|r| to_run(r, &rec, log)).collect();
    // The logs go with the record: the sandbox folder is cleared out after a few runs.
    if let Some(out) = out_dir.as_deref() {
        let stamp: String = when.chars().filter(char::is_ascii_digit).collect();
        match collect_logs(out, &docs, &stamp, LOG_LIMITS) {
            Ok(None) => {}
            Ok(Some((rel, n))) => {
                log(&format!(
                    "adtwrap: {n} log(s) zipped to Documentation\\{}",
                    rel.replace('/', "\\")
                ));
                for r in &mut runs {
                    r.logs = Some(rel.clone());
                }
            }
            Err(e) => log(&format!("adtwrap: the logs could not be zipped: {e}")),
        }
    }
    // The run may have taken an hour: the package may be a colleague's by now.
    lock.still_held()?;
    t.record(&runs)?;
    // Last, where it is seen: the sandbox's state was logged before the results.
    if matches!(opts.place, Place::Sandbox) {
        log(if opts.keep_open {
            "adtwrap: done; Windows Sandbox stays open (Close the open sandbox… or its window closes it)"
        } else {
            "adtwrap: done; Windows Sandbox is closed"
        });
    }
    Ok(runs)
}

/// The company's footprint ignore list (`.adtwrap\footprint-ignore.txt`).
pub const FOOTPRINT_IGNORE: &str = "footprint-ignore.txt";

/// What a footprint leaves out: what Windows changes on its own, the company's list and the
/// package's `[test] ignore`.
pub fn footprint_ignore(company: &Company, project: &adtwrap_types::Project) -> Ignore {
    let mut ignore = Ignore::builtin();
    if let Ok(text) = std::fs::read_to_string(company.meta_dir().join(FOOTPRINT_IGNORE)) {
        ignore.add(&text);
    }
    for p in &project.test.ignore {
        ignore.add_pattern(p);
    }
    for p in per_user_leftovers(project) {
        ignore.add_pattern(&p);
    }
    ignore
}

/// What an uninstall leaves on purpose when the per-user part cleans up: the `_Cleanup`
/// Active Setup entry (in HKLM and the copy each user who ran it has) and the stub it
/// runs, until the next install removes them. The package's own entry must still go.
fn per_user_leftovers(project: &adtwrap_types::Project) -> Vec<String> {
    let pu = &project.per_user;
    if !pu.is_active() || !pu.cleanup_on_uninstall {
        return Vec::new();
    }
    let key = pu.key_for(&project.app);
    let cleanup = adtwrap_gen::per_user::cleanup_key(&key);
    let components = adtwrap_gen::per_user::INSTALLED_COMPONENTS;
    vec![
        format!(r"registry:HKLM\{components}\{cleanup}\*"),
        format!(r"registry:HKU\*\Software\Microsoft\Active Setup\Installed Components\{cleanup}\*"),
        format!(
            r"file:C:\Program Files\{}\{key}\*",
            adtwrap_gen::per_user::FOLDER
        ),
        format!(r"file:C:\Program Files\{}", adtwrap_gen::per_user::FOLDER),
        r"file:C:\Program Files\adtwrap".to_string(),
    ]
}

/// An uninstall is judged against the machine before the first step: anything still there
/// is left behind. A snapshot shows what differs from the start; other steps what they
/// changed themselves.
/// A first install of this version also suggests detection rules from what it added, and
/// names the Add/Remove Programs entries it made.
fn step_footprint(
    out: &Path,
    r: &StepResult,
    ignore: &Ignore,
) -> Option<(Footprint, Vec<DetectionSuggestion>, Vec<UninstallEntry>)> {
    let judge = r.kind.eq_ignore_ascii_case("Uninstall");
    let since_start = judge || r.kind.eq_ignore_ascii_case("Snapshot");
    let (path, text) = adtwrap_runner::step_difference(out, r.number, since_start)?;
    let entries = footprint::parse(&text);
    let mut ignore = with_log_dirs(out, ignore);
    let mut shared = Vec::new();
    if judge {
        let names = adtwrap_runner::frameworks(out, r.number);
        for (name, pattern) in footprint::added_frameworks(&entries, &names) {
            ignore.add_pattern(&pattern);
            shared.push(name);
        }
    }
    let mut fp = footprint::build(&entries, &ignore, judge);
    fp.shared = shared;
    fp.file = path.display().to_string();
    let (suggestions, uninstall) = if first_install(r) {
        (
            footprint::suggest_detection(&entries),
            footprint::uninstall_entries(&entries),
        )
    } else {
        (Vec::new(), Vec::new())
    };
    Some((fp, suggestions, uninstall))
}

fn first_install(r: &StepResult) -> bool {
    r.kind.eq_ignore_ascii_case("Install") && !r.previous && r.check.is_none()
}

/// `ignore` and the folders the toolkit logs to in this run, which `run.ps1` reads from the
/// package's own config.psd1 (a company template often moves them): its logs are not the
/// package's footprint. A folder right below a drive or below ProgramData is too broad to
/// leave out and stays counted.
fn with_log_dirs(out: &Path, ignore: &Ignore) -> Ignore {
    let mut ignore = ignore.clone();
    for dir in adtwrap_runner::log_dirs(out) {
        let dir = dir.trim_end_matches('\\');
        if dir.split('\\').filter(|p| !p.is_empty()).count() >= 3 {
            ignore.add_pattern(&format!("file:{dir}\\*"));
        }
    }
    ignore
}

/// The key a new package's detection rule waits for until a test install shows it.
const PLACEHOLDER_KEY: &str = "<key written by the installer>";

/// Uses what the last sandbox test found for the package: its uninstall entry as the
/// detection rule (in place of the proposal's placeholder) and its display name for
/// `Uninstall-ADTApplication` when the name from the installer would not find it, and the
/// programs it added as the processes to close when the package names none. Saves the project
/// when something changed; says what it did or why not.
pub fn apply_test_findings(company: &Company, project_dir: &Path) -> Result<Vec<String>> {
    let pd = ProjectDir::open(project_dir)?;
    let _lock = crate::hold(&pd.root, &Env::current())?;
    let runs = test_runs(&pd.root, company);
    let Some(run) = runs.iter().rev().find(|r| !r.uninstall_entries.is_empty()) else {
        return Ok(vec![
            "No sandbox test has found an uninstall entry yet; test an install first".into(),
        ]);
    };
    let mut project = pd.project.clone();
    let mut notes = apply_findings(&mut project, &run.uninstall_entries, &run.when);
    notes.extend(close_programs(&mut project, &run.programs));
    if project != pd.project {
        crate::project::save_project(&pd.root, &project)?;
    }
    Ok(notes)
}

/// Fills an empty list of processes to close with the programs a test install added: nothing
/// in an EXE tells them beforehand. A list of the packager's own stays as it is.
fn close_programs(project: &mut Project, programs: &[String]) -> Option<String> {
    let mut found: Vec<&str> = Vec::new();
    for p in programs {
        // The sandbox wrote these: only what can be a program's name counts.
        let name = match p.rsplit_once('.') {
            Some((n, e)) if e.eq_ignore_ascii_case("exe") => n.trim(),
            _ => continue,
        };
        if name.is_empty()
            || name.chars().count() > 100
            || name.contains(|c: char| c.is_control() || r#"\/:*?"<>|[]"#.contains(c))
            || adtwrap_inspect::is_helper(name)
            || found.iter().any(|f| f.eq_ignore_ascii_case(name))
        {
            continue;
        }
        found.push(name);
    }
    found.truncate(8);
    let list = &mut project.behaviour.processes_to_close;
    if list.is_empty() {
        if found.is_empty() {
            return None;
        }
        *list = found
            .iter()
            .map(|n| ProcessToClose::Name((*n).to_string()))
            .collect();
        return Some(format!(
            "Behaviour now closes {} before the install and the uninstall",
            found.join(", ")
        ));
    }
    found.retain(|n| !list.iter().any(|p| p.name().eq_ignore_ascii_case(n)));
    (!found.is_empty()).then(|| {
        format!(
            "The test also found {}, which Behaviour does not close; add what people have open",
            found.join(", ")
        )
    })
}

fn apply_findings(project: &mut Project, entries: &[UninstallEntry], when: &str) -> Vec<String> {
    let app = alnum(&project.app.name);
    let matching: Vec<&UninstallEntry> = entries
        .iter()
        .filter(|u| {
            let name = alnum(&short_name(&u.display_name));
            !app.is_empty()
                && (alnum(&u.display_name).contains(&app)
                    || (!name.is_empty() && app.contains(&name)))
        })
        .collect();
    let entry = match (matching.as_slice(), entries) {
        ([one], _) => *one,
        ([], [only]) => only,
        _ => {
            let names: Vec<&str> = entries.iter().map(|u| u.display_name.as_str()).collect();
            return vec![format!(
                "The test found several uninstall entries ({}); pick the package's in the Detection step",
                names.join(", ")
            )];
        }
    };
    let mut notes = Vec::new();
    let found = if entry.display_name.contains(&entry.display_version) {
        entry.display_name.clone()
    } else {
        format!("{} {}", entry.display_name, entry.display_version)
    };

    // Detection: the uninstall entry in place of the placeholder.
    let rule = footprint::uninstall_rule(entry);
    let placeholder = |r: &DetectionRule| matches!(r, DetectionRule::Registry { key, .. } if key.contains(PLACEHOLDER_KEY));
    if project.detection.contains(&rule) {
        notes.push(format!("Detection already looks for {found}"));
    } else if let Some(i) = project.detection.iter().position(placeholder) {
        project.detection[i] = rule;
        project.detection.retain(|r| !placeholder(r));
        notes.push(format!(
            "Detection now looks for {found} (sandbox test {when})"
        ));
    } else if project.detection.is_empty() {
        project.detection.push(rule);
        notes.push(format!(
            "Detection now looks for {found} (sandbox test {when})"
        ));
    } else {
        notes.push(format!(
            "Detection has rules of its own; the test suggests {found} in the Detection step"
        ));
    }

    // Uninstall: a name Uninstall-ADTApplication finds the entry by.
    let shown = alnum(&entry.display_name);
    for action in project
        .uninstall
        .iter_mut()
        .filter(|a| a.command.as_deref() == Some("Uninstall-ADTApplication"))
    {
        let Some(ParamValue::String(name)) = action.params.get("Name") else {
            continue;
        };
        let exact = action.params.iter().any(|(k, v)| {
            k.eq_ignore_ascii_case("NameMatch")
                && v.as_str().is_some_and(|m| m.eq_ignore_ascii_case("Exact"))
        });
        let wanted = alnum(name);
        let finds = if exact {
            entry.display_name.eq_ignore_ascii_case(name.trim())
        } else if wanted.is_empty() {
            // A name in other letters than English ones.
            !name.trim().is_empty()
                && entry
                    .display_name
                    .to_lowercase()
                    .contains(&name.trim().to_lowercase())
        } else {
            shown.contains(&wanted)
        };
        if finds {
            notes.push(format!(
                "The uninstall already finds \"{}\"",
                entry.display_name
            ));
            continue;
        }
        let name = if exact {
            entry.display_name.clone()
        } else {
            short_name(&entry.display_name)
        };
        notes.push(format!(
            "The uninstall now looks for \"{name}\" (was \"{}\")",
            match action.params.get("Name") {
                Some(ParamValue::String(old)) => old.as_str(),
                _ => "",
            }
        ));
        action
            .params
            .insert("Name".into(), ParamValue::String(name));
    }

    // The installer registers a quiet uninstall of its own: Uninstall-ADTApplication runs it
    // as it is, and an ArgumentList (the framework's guess) would replace its arguments.
    if let Some(quiet) = entry
        .quiet_uninstall_string
        .as_deref()
        .filter(|q| !q.trim().is_empty())
    {
        for action in project
            .uninstall
            .iter_mut()
            .filter(|a| a.command.as_deref() == Some("Uninstall-ADTApplication"))
        {
            if action.params.shift_remove("ArgumentList").is_some() {
                notes.push(format!(
                    "The uninstall runs the installer's own quiet uninstall ({quiet}) instead of guessed switches"
                ));
            }
        }
    }
    notes
}

/// Letters and digits only, lower case: "7-Zip 25.01" and "7zip" compare alike.
fn alnum(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// A display name without its version or edition: "WinSCP 6.5.6" → "WinSCP", "MakeMKV
/// v1.18.4" → "MakeMKV", "7-Zip 25.01 (x64 edition)" → "7-Zip". `Uninstall-ADTApplication`
/// matches on part of the name, so a later version is found as well.
fn short_name(display_name: &str) -> String {
    // The first word is the name whatever it starts with ("7-Zip", "1Password").
    let words: Vec<&str> = display_name
        .split_whitespace()
        .enumerate()
        .take_while(|(i, w)| {
            let w = w.trim_start_matches(['v', 'V']);
            *i == 0 || !(w.starts_with('(') || w.chars().next().is_some_and(|c| c.is_ascii_digit()))
        })
        .map(|(_, w)| w)
        .collect();
    if words.is_empty() {
        display_name.trim().to_string()
    } else {
        words.join(" ")
    }
}

/// The footprint of a difference file a sandbox wrote (`out\snap\<n>-step.tsv` and the
/// like), after the built-in ignore list and, when given, a company's. With `judge`, as an
/// uninstall is judged. For finding Windows noise the list does not cover yet.
pub fn footprint_of_file(path: &Path, company: Option<&Company>, judge: bool) -> Result<Footprint> {
    let text = std::fs::read_to_string(path).map_err(io(path))?;
    let mut ignore = Ignore::builtin();
    if let Some(c) = company
        && let Ok(extra) = std::fs::read_to_string(c.meta_dir().join(FOOTPRINT_IGNORE))
    {
        ignore.add(&extra);
    }
    let mut fp = footprint::build(&footprint::parse(&text), &ignore, judge);
    fp.file = path.display().to_string();
    Ok(fp)
}

/// Adds a pattern to the company's footprint ignore list, unless it is there already.
pub fn ignore_for_company(company: &Company, pattern: &str) -> Result<()> {
    let pattern = pattern.trim();
    if pattern.is_empty() || pattern.contains(['\r', '\n']) {
        return Err(Error::Other("not an ignore pattern".into()));
    }
    let _turn = adtwrap_workspace::lock::company(&company.root)?;
    let mut text = read_ignore_list(company)?.unwrap_or_else(|| {
        "# Footprint entries adtwrap leaves out for every package of this company (Windows\n# noise, shared runtimes). One pattern per line; see [test] ignore in adtwrap.toml.\n".into()
    });
    if text.lines().any(|l| l.trim().eq_ignore_ascii_case(pattern)) {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(pattern);
    text.push('\n');
    write_ignore_list(company, &text)
}

/// The company's ignore list as it is, for changing it; `None` when there is none. A list
/// that cannot be read is an error: written over, the patterns in it would be gone.
fn read_ignore_list(company: &Company) -> Result<Option<String>> {
    let path = company.meta_dir().join(FOOTPRINT_IGNORE);
    company.inside().check(&path).map_err(io(&path))?;
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(&path)(e)),
    }
}

/// Writes the company's ignore list, through no link: every packager can change the folder.
fn write_ignore_list(company: &Company, text: &str) -> Result<()> {
    let path = company.meta_dir().join(FOOTPRINT_IGNORE);
    Ok(company.write_file(&path, text.as_bytes())?)
}

/// The patterns in the company's footprint ignore list, without comments and blank lines.
pub fn company_ignore(company: &Company) -> Vec<String> {
    std::fs::read_to_string(company.meta_dir().join(FOOTPRINT_IGNORE))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// Rewrites the company's footprint ignore list with `patterns`, in that order. The
/// comments stay, at the top; duplicates and blank patterns go.
///
/// `was` is the list as the packager's window read it. With it, only what the packager
/// added and removed is applied to the list as it is in the folder now, so a pattern a
/// colleague added meanwhile stays and one a colleague removed stays out.
pub fn set_company_ignore(
    company: &Company,
    patterns: &[String],
    was: Option<&[String]>,
) -> Result<Vec<String>> {
    let _turn = adtwrap_workspace::lock::company(&company.root)?;
    let old = read_ignore_list(company)?.unwrap_or_default();
    let merged;
    let patterns = match was {
        None => patterns,
        Some(was) => {
            let has = |list: &[String], p: &str| {
                list.iter().any(|x| x.trim().eq_ignore_ascii_case(p.trim()))
            };
            let mut now = company_ignore(company);
            now.retain(|p| !has(was, p) || has(patterns, p));
            // In the packager's order where it is theirs to give, the colleague's after.
            let mut list: Vec<String> = patterns
                .iter()
                .filter(|p| has(&now, p) || !has(was, p))
                .cloned()
                .collect();
            list.extend(now.into_iter().filter(|p| !has(patterns, p)));
            merged = list;
            &merged[..]
        }
    };
    let mut comments: Vec<&str> = old
        .lines()
        .map(str::trim_end)
        .filter(|l| l.trim_start().starts_with('#'))
        .collect();
    if comments.is_empty() {
        comments = vec![
            "# Footprint entries adtwrap leaves out for every package of this company (Windows",
            "# noise, shared runtimes). One pattern per line; see [test] ignore in adtwrap.toml.",
        ];
    }
    let mut kept: Vec<String> = Vec::new();
    for p in patterns.iter().map(|p| p.trim()) {
        if p.contains(['\r', '\n']) {
            return Err(Error::Other(format!("`{p}` is not an ignore pattern")));
        }
        if p.is_empty() || p.starts_with('#') || kept.iter().any(|k| k.eq_ignore_ascii_case(p)) {
            continue;
        }
        kept.push(p.to_string());
    }
    let mut text = comments.join("\n");
    text.push('\n');
    for p in &kept {
        text.push_str(p);
        text.push('\n');
    }
    write_ignore_list(company, &text)?;
    Ok(kept)
}

/// Applies the ignore lists as they are now to the recorded runs' footprints, so an entry
/// marked "ignore" no longer counts against an uninstall, and refreshes the report.
pub fn rejudge_tests(company: &Company, project_dir: &Path) -> Result<Vec<TestRun>> {
    let pd = ProjectDir::open(project_dir)?;
    let package = PackagePath::from_project_dir(&company.root, &pd.root)
        .ok_or_else(|| Error::Other(format!("{} is not a Project folder", pd.root.display())))?;
    let ignore = footprint_ignore(company, &pd.project);
    let mut runs = crate::build::read_tests_strict(&package)?;
    for fp in runs.iter_mut().filter_map(|r| r.footprint.as_mut()) {
        footprint::refilter(fp, &ignore);
    }
    let inside = package.inside();
    inside
        .create_dir_all(&package.documentation())
        .map_err(io(package.documentation()))?;
    write_inside(
        &inside,
        &package.documentation().join(TEST_RUNS),
        &serde_json::to_string_pretty(&runs).expect("test runs serialise"),
    )?;
    crate::new::update_index_at(&package.root, &package);
    refresh_report(&pd, &package)?;
    Ok(runs)
}

/// One line for the log: "Uninstall: clean" or "Install: 3 files, 2 registry".
pub fn footprint_summary(kind: &str, fp: &Footprint) -> String {
    let counts = fp
        .counts
        .iter()
        .map(|(c, n)| format!("{n} {}", c.label().to_lowercase()))
        .collect::<Vec<_>>()
        .join(", ");
    let shared = if fp.shared.is_empty() {
        String::new()
    } else {
        format!(" (shared frameworks stay: {})", fp.shared.join(", "))
    };
    match fp.verdict {
        Verdict::Clean => format!("adtwrap: {kind}: clean, nothing left behind{shared}"),
        Verdict::LeftBehind => format!("adtwrap: {kind}: left behind: {counts}{shared}"),
        Verdict::Changes if counts.is_empty() => format!("adtwrap: {kind}: changed nothing"),
        Verdict::Changes => format!("adtwrap: {kind}: changed {counts}"),
    }
}

/// How many earlier sandbox runs stay in the sandbox folder, and how long a run is left
/// alone whatever their number: a session's folder is in use while its sandbox runs.
const SANDBOX_RUNS_KEPT: usize = 5;
const SANDBOX_RUN_AGE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Removes earlier sandbox runs from `root`, each a copy of a release: all but the `keep`
/// newest, and of those only the ones not touched for `age`. Only folders laid out as a run
/// (`<name>-<number>` with `run\run.ps1`) are removed, since the folder may be one the
/// packager picked; what cannot be removed is left for the next time.
fn prune_sandbox_runs(root: &Path, keep: usize, age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let is_run = |e: &std::fs::DirEntry| {
        let named = e
            .file_name()
            .to_string_lossy()
            .rsplit_once('-')
            .is_some_and(|(name, n)| {
                !name.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
            });
        named
            && e.file_type().is_ok_and(|t| t.is_dir())
            && e.path().join("run").join("run.ps1").is_file()
    };
    let mut runs: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter(is_run)
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    runs.sort();
    let now = std::time::SystemTime::now();
    let beyond = runs.len().saturating_sub(keep);
    for (modified, path) in runs.into_iter().take(beyond) {
        if now.duration_since(modified).is_ok_and(|d| d >= age) {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// `%USERPROFILE%\.adtwrap\sandbox`, unless Settings → Paths names another folder.
pub fn default_sandbox_root() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(".adtwrap")
        .join("sandbox")
}

/// Where sandbox runs are prepared. It must be a local folder (a package may live on a share)
/// and not under AppData: the Windows Sandbox app cannot map folders from there and fails to
/// start with "path not found" or "file not found".
pub fn sandbox_root(settings: &Settings) -> Result<PathBuf> {
    let root = settings
        .paths
        .sandbox
        .clone()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(default_sandbox_root);
    check_sandbox_root(&root)?;
    Ok(root)
}

pub fn check_sandbox_root(root: &Path) -> Result<()> {
    let text = root.display().to_string();
    let lower = text.to_ascii_lowercase().replace('/', "\\");
    if !root.is_absolute() {
        return Err(Error::Other(format!(
            "the sandbox folder {text} is not a full path"
        )));
    }
    if lower.starts_with("\\\\") {
        return Err(Error::Other(format!(
            "the sandbox folder {text} is on a network share; Windows Sandbox needs a local folder"
        )));
    }
    if lower.contains("\\appdata\\") || lower.ends_with("\\appdata") {
        return Err(Error::Other(format!(
            "the sandbox folder {text} is under AppData, which Windows Sandbox cannot map; pick another folder under Settings → Paths"
        )));
    }
    Ok(())
}

fn detection_script(package: &PackagePath) -> Option<PathBuf> {
    let dir = package.release_detection();
    // The one with the package's name: an older adtwrap left the script of a former name
    // beside it.
    if let Ok(pd) = ProjectDir::open(&package.project()) {
        let named = dir.join(crate::build::detect_script_name(&pd.project));
        if named.is_file() {
            return Some(named);
        }
    }
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("Detect-") && n.ends_with(".ps1"))
        })
}

/// Other versions of the same app that have been built, newest first: the candidates to
/// install before this one.
pub fn built_versions(project_dir: &Path, company: &Company) -> Vec<String> {
    let Some(p) = PackagePath::from_project_dir(&company.root, project_dir) else {
        return Vec::new();
    };
    p.siblings()
        .into_iter()
        .filter(|v| {
            PackagePath {
                version: v.clone(),
                ..p.clone()
            }
            .release_psadt()
            .join(adtwrap_runner::LAUNCHER)
            .is_file()
        })
        .collect()
}

/// The recorded runs, oldest first.
pub fn test_runs(project_dir: &Path, company: &Company) -> Vec<TestRun> {
    PackagePath::from_project_dir(&company.root, project_dir)
        .map(|p| read_tests(&p))
        .unwrap_or_default()
}

fn record(package: &PackagePath, runs: &[TestRun]) -> Result<()> {
    let mut all = crate::build::read_tests_strict(package)?;
    all.extend(runs.iter().cloned());
    let path = package.documentation().join(TEST_RUNS);
    let inside = package.inside();
    inside
        .create_dir_all(&package.documentation())
        .map_err(io(package.documentation()))?;
    write_inside(
        &inside,
        &path,
        &serde_json::to_string_pretty(&all).expect("test runs serialise"),
    )
}

/// Rewrites PACKAGING-REPORT.md with the recorded runs, from what the last build saved.
pub(crate) fn refresh_report(pd: &ProjectDir, package: &PackagePath) -> Result<()> {
    let Ok(text) = std::fs::read_to_string(package.release().join(REPORT_INFO)) else {
        return Ok(());
    };
    let Ok(mut info) = serde_json::from_str::<DocsInfo>(&text) else {
        return Ok(());
    };
    info.tests = read_tests(package);
    // Its settings say whose approvals count.
    let company = Company::open("", &package.root)?;
    info.approval = Some(crate::approval::report_line(&company, package));
    write_inside(
        &package.inside(),
        &package.documentation().join("PACKAGING-REPORT.md"),
        &docs::packaging_report(&pd.project, &info)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A silent step `number` that ran without a check, screenshot or footprint.
    fn step(kind: &str, number: u32) -> StepResult {
        StepResult {
            kind: kind.into(),
            mode: "Silent".into(),
            exit_code: 0,
            detection: "installed".into(),
            previous: false,
            previous_detection: None,
            number,
            seconds: None,
            footprint: false,
            check: None,
            check_passed: None,
            check_detail: None,
            screenshot: None,
            programs: Vec::new(),
        }
    }

    #[test]
    fn an_earlier_rule_that_also_matches_is_not_called_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let ignore = Ignore::default();
        let rec = Recording {
            earlier: Some("1.0"),
            when: "2026-11-19 18:50",
            place: "Windows Sandbox",
            out: None,
            ignore: &ignore,
            docs: tmp.path(),
        };
        let detection = |this: &str, earlier: &str| {
            let r = StepResult {
                detection: this.into(),
                previous_detection: Some(earlier.into()),
                ..step("Install", 2)
            };
            to_run(r, &rec, &mut |_| {}).detection
        };
        assert_eq!(
            detection("installed", "installed"),
            "installed; 1.0's detection matches as well (a rule for that version or later does)"
        );
        assert_eq!(
            detection("installed", "not installed"),
            "installed; 1.0 not installed"
        );
        assert_eq!(
            detection("not installed", "installed"),
            "not installed; 1.0 installed"
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_company_ignore_list_is_not_written_through_a_link_or_over_a_damaged_file() {
        let tmp = tempfile::tempdir().unwrap();
        let company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        let path = company.meta_dir().join(FOOTPRINT_IGNORE);
        let refused = |why: &str| {
            for e in [
                ignore_for_company(&company, "a").unwrap_err(),
                set_company_ignore(&company, &["a".into()], None).unwrap_err(),
                set_company_ignore(&company, &["a".into()], Some(&[])).unwrap_err(),
            ] {
                assert!(e.to_string().contains(why), "{e}");
            }
        };
        std::fs::write(&path, b"b\xff\n").unwrap();
        refused(FOOTPRINT_IGNORE);
        assert_eq!(std::fs::read(&path).unwrap(), b"b\xff\n");

        let elsewhere = tmp.path().join("elsewhere");
        std::fs::rename(company.meta_dir(), &elsewhere).unwrap();
        std::fs::remove_file(elsewhere.join(FOOTPRINT_IGNORE)).unwrap();
        let made = std::process::Command::new("cmd.exe")
            .args(["/c", "mklink", "/J"])
            .arg(company.meta_dir())
            .arg(&elsewhere)
            .output()
            .unwrap();
        assert!(made.status.success());
        refused("is a link");
        assert!(!elsewhere.join(FOOTPRINT_IGNORE).exists());
    }

    #[test]
    fn the_company_ignore_list_is_edited_as_a_list() {
        let tmp = tempfile::tempdir().unwrap();
        let company = Company::init("Contoso", tmp.path()).unwrap();
        assert!(company_ignore(&company).is_empty());
        ignore_for_company(&company, r"file:C:\Windows\Prefetch\*").unwrap();
        let kept = set_company_ignore(
            &company,
            &[
                r"file:C:\Windows\Prefetch\*".into(),
                "  ".into(),
                r"registry:HKLM\SOFTWARE\Contoso\*".into(),
                r"FILE:c:\windows\prefetch\*".into(),
            ],
            None,
        )
        .unwrap();
        assert_eq!(kept.len(), 2);
        assert_eq!(company_ignore(&company), kept);
        let text = std::fs::read_to_string(company.meta_dir().join(FOOTPRINT_IGNORE)).unwrap();
        assert!(text.starts_with("# Footprint entries"));
        assert!(set_company_ignore(&company, &["a\nb".into()], None).is_err());
    }

    /// A packager saves the list from a window that read it a while ago: what colleagues
    /// added and removed since stays as they left it.
    #[test]
    fn saving_the_ignore_list_keeps_what_colleagues_changed() {
        let tmp = tempfile::tempdir().unwrap();
        let company = Company::init("Contoso", tmp.path()).unwrap();
        let list = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let was = set_company_ignore(&company, &list(&["a", "b", "c"]), None).unwrap();
        // Meanwhile a colleague removes b and adds d.
        ignore_for_company(&company, "d").unwrap();
        set_company_ignore(&company, &list(&["a", "c", "d"]), None).unwrap();
        // This window removes a and adds e, on top of the list it read.
        let kept = set_company_ignore(&company, &list(&["b", "c", "e"]), Some(&was)).unwrap();
        assert_eq!(kept, list(&["c", "e", "d"]));
        assert_eq!(company_ignore(&company), kept);
    }

    fn entry(key: &str, name: &str, version: &str) -> UninstallEntry {
        UninstallEntry {
            key: format!(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{key}"),
            display_name: name.into(),
            display_version: version.into(),
            uninstall_string: None,
            quiet_uninstall_string: None,
            msi: false,
        }
    }

    /// What `adtwrap new` proposes for an EXE: a placeholder rule and the installer's name.
    fn exe_project(name: &str) -> Project {
        let mut p = Project::new(adtwrap_types::App::new("Vendor", name, "6.5.6"));
        p.uninstall.push(
            adtwrap_types::Action::command(
                adtwrap_types::Phase::Main,
                "Uninstall-ADTApplication",
                "Uninstall",
            )
            .with("Name", "WinSCP Setup")
            .with("ApplicationType", "EXE"),
        );
        p.detection.push(DetectionRule::Registry {
            hive: "HKLM".into(),
            key: format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{PLACEHOLDER_KEY}"),
            value: Some("DisplayVersion".into()),
            check: adtwrap_types::RegistryCheck::Version(
                adtwrap_types::VersionOp::GreaterThanOrEqual,
            ),
            data: Some("6.5.6".into()),
            wow6432: false,
        });
        p
    }

    #[test]
    fn a_cleanup_leaves_only_its_own_entry_and_stub() {
        let mut p =
            adtwrap_types::Project::new(adtwrap_types::App::new("Igor Pavlov", "7-Zip", "24.09"));
        assert!(per_user_leftovers(&p).is_empty());
        p.per_user.registry.push(adtwrap_types::PerUserValue {
            key: r"Software\7-Zip".into(),
            ..Default::default()
        });
        let mut ignore = Ignore::default();
        for l in per_user_leftovers(&p) {
            ignore.add_pattern(&l);
        }
        let ignored = |kind: &str, item: &str| {
            let e = adtwrap_runner::footprint::parse(&format!("+\t{kind}\t{item}\t"));
            ignore.matches(&e[0])
        };
        let components = r"HKLM\SOFTWARE\Microsoft\Active Setup\Installed Components";
        assert!(ignored(
            "R",
            &format!(r"{components}\Igor_Pavlov_7-Zip_Cleanup|StubPath")
        ));
        assert!(ignored(
            "R",
            r"HKU\S-1-5-21-1\Software\Microsoft\Active Setup\Installed Components\Igor_Pavlov_7-Zip_Cleanup|Version"
        ));
        assert!(ignored(
            "F",
            r"C:\Program Files\adtwrap\PerUser\Igor_Pavlov_7-Zip\PerUser-Igor_Pavlov_7-Zip.ps1"
        ));
        // The package's own entry and what the users got must still go.
        assert!(!ignored(
            "R",
            &format!(r"{components}\Igor_Pavlov_7-Zip|StubPath")
        ));
        assert!(!ignored("R", r"HKU\S-1-5-21-1\Software\7-Zip|Theme"));
        p.per_user.cleanup_on_uninstall = false;
        assert!(per_user_leftovers(&p).is_empty());
    }

    #[test]
    fn findings_replace_the_placeholder_and_fix_the_uninstall_name() {
        let mut p = exe_project("WinSCP");
        let entries = [
            entry(
                "{VC-RUNTIME}",
                "Microsoft Visual C++ 2015-2022 Redistributable (x64)",
                "14.40",
            ),
            entry("winscp3_is1", "WinSCP 6.5.6", "6.5.6"),
        ];
        let notes = apply_findings(&mut p, &entries, "2026-10-18 01:00");
        assert_eq!(p.detection.len(), 1);
        match &p.detection[0] {
            DetectionRule::Registry { key, data, .. } => {
                assert!(key.ends_with(r"\Uninstall\winscp3_is1"), "{key}");
                assert_eq!(data.as_deref(), Some("6.5.6"));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            p.uninstall[0].params.get("Name"),
            Some(&ParamValue::String("WinSCP".into()))
        );
        assert_eq!(notes.len(), 2, "{notes:?}");

        // Again: nothing more to do.
        let again = p.clone();
        apply_findings(&mut p, &entries, "later");
        assert_eq!(p, again);
    }

    #[test]
    fn the_programs_a_test_found_fill_an_empty_close_list() {
        let list = |p: &Project| -> Vec<String> {
            let l = &p.behaviour.processes_to_close;
            l.iter().map(|x| x.name().to_string()).collect()
        };
        let found = [
            "vlc.exe",
            "VLC.EXE",
            "uninstall.exe",
            "a*.exe",
            "x.cmd",
            ".exe",
        ]
        .map(String::from);
        let mut p = exe_project("VLC");
        assert_eq!(close_programs(&mut p, &[]), None);
        let note = close_programs(&mut p, &found).unwrap();
        assert!(note.contains("closes vlc before"), "{note}");
        assert_eq!(list(&p), ["vlc"]);
        // Again: nothing more to do, and a list of one's own is only told what it lacks.
        assert_eq!(close_programs(&mut p, &found), None);
        let note = close_programs(&mut p, &["Player.exe".into()]).unwrap();
        assert!(note.contains("also found Player"), "{note}");
        assert_eq!(list(&p), ["vlc"]);
    }

    /// An installer that registers a quiet uninstall gets it run as it is.
    #[test]
    fn a_registered_quiet_uninstall_wins_over_guessed_switches() {
        let with_switches = || {
            let mut p = exe_project("WinSCP");
            p.uninstall[0]
                .params
                .insert("ArgumentList".into(), ParamValue::String("/S".into()));
            p
        };
        let mut e = entry("winscp3_is1", "WinSCP 6.5.6", "6.5.6");
        e.quiet_uninstall_string = Some(r#""C:\Program Files\WinSCP\unins000.exe" /SILENT"#.into());
        let mut p = with_switches();
        let notes = apply_findings(&mut p, std::slice::from_ref(&e), "now");
        assert!(!p.uninstall[0].params.contains_key("ArgumentList"));
        assert!(
            notes.iter().any(|n| n.contains("own quiet uninstall")),
            "{notes:?}"
        );

        // Without one, the switches stay.
        e.quiet_uninstall_string = None;
        let mut q = with_switches();
        apply_findings(&mut q, &[e], "now");
        assert!(q.uninstall[0].params.contains_key("ArgumentList"));
    }

    /// Judging the runs again writes them in the package only, and keeps what it cannot read.
    #[cfg(windows)]
    #[test]
    fn runs_are_not_judged_again_through_a_link_or_over_a_damaged_file() {
        let tmp = tempfile::tempdir().unwrap();
        let company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        let p = PackagePath::new(&company.root, "V", "App", "1.0").unwrap();
        let project = Project::new(adtwrap_types::App::new("V", "App", "1.0"));
        p.create(project, docs::NOTES_TEMPLATE).unwrap();
        let docs = p.documentation();
        let runs = docs.join(TEST_RUNS);
        assert!(rejudge_tests(&company, &p.project()).unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(&runs).unwrap(), "[]");

        std::fs::write(&runs, "[{").unwrap();
        let e = rejudge_tests(&company, &p.project()).unwrap_err();
        assert!(e.to_string().contains("cannot be read"), "{e}");
        assert_eq!(std::fs::read_to_string(&runs).unwrap(), "[{");

        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::remove_dir_all(&docs).unwrap();
        let made = std::process::Command::new("cmd.exe")
            .args(["/c", "mklink", "/J"])
            .arg(&docs)
            .arg(&elsewhere)
            .output()
            .unwrap();
        assert!(made.status.success());
        let e = rejudge_tests(&company, &p.project()).unwrap_err();
        assert!(e.to_string().contains("is a link"), "{e}");
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
    }

    #[test]
    fn several_entries_without_a_match_change_nothing() {
        let mut p = exe_project("Meshmixer");
        let before = p.clone();
        let entries = [
            entry("a", "Autodesk Something", "1"),
            entry("b", "Runtime", "2"),
        ];
        let notes = apply_findings(&mut p, &entries, "now");
        assert_eq!(p, before);
        assert!(notes[0].contains("several uninstall entries"));
    }

    /// Windows Terminal: UI.Xaml may stay for other apps, its own files may not.
    #[test]
    fn a_framework_that_stays_is_named_and_not_judged() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path();
        std::fs::create_dir(out.join("snap")).unwrap();
        let ui = "Contoso.Ui.2_2.8.0.0_x64__8wekyb3d8bbwe";
        let app = "Contoso.App_1.0.0.0_x64__8wekyb3d8bbwe";
        let folder = |name: &str| {
            let d = format!(r"C:\Program Files\WindowsApps\{name}");
            format!("+\tD\t{d}\t\n+\tF\t{d}\\AppxManifest.xml\t1|2\n")
        };
        // Names that are no package's folder, or that were not added, count for nothing.
        std::fs::write(
            out.join("frameworks-2.txt"),
            format!(
                "\u{feff}{}\r\n*_*_*_*_*\r\nOther_1_x64__a\r\n",
                ui.to_lowercase()
            ),
        )
        .unwrap();
        let mut r = step("Uninstall", 2);
        r.footprint = true;
        let judge = |text: String| {
            std::fs::write(out.join(r"snap").join("2-start.tsv"), text).unwrap();
            step_footprint(out, &r, &Ignore::default()).unwrap().0
        };
        let fp = judge(folder(ui));
        assert_eq!(fp.verdict, Verdict::Clean, "{:?}", fp.lines);
        assert_eq!(fp.shared, [ui.to_lowercase()]);
        assert!(footprint_summary("Uninstall", &fp).contains("shared frameworks stay"));
        let fp = judge(folder(ui) + &folder(app));
        assert_eq!(fp.verdict, Verdict::LeftBehind);
        assert_eq!(fp.lines.len(), 1);
        assert!(fp.lines[0].item.ends_with(app));
    }

    #[test]
    fn the_toolkits_log_folders_are_not_the_package() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("log-dirs.txt"),
            "\u{feff}C:\\WINDOWS\\Logs\\Software\r\nC:\\ProgramData\\Contoso\\Logs\r\nC:\\ProgramData\r\n",
        )
        .unwrap();
        let ignore = with_log_dirs(tmp.path(), &Ignore::default());
        let file = |item: &str| footprint::parse(&format!("+\tF\t{item}\t1|2\n"));
        let kept = |item: &str| footprint::build(&file(item), &ignore, true).total;
        assert_eq!(kept(r"C:\ProgramData\Contoso\Logs\App_Install.log"), 0);
        // Too broad to leave out: ProgramData itself.
        assert_eq!(kept(r"C:\ProgramData\Vendor\settings.ini"), 1);
    }

    #[test]
    fn display_names_lose_their_version() {
        assert_eq!(short_name("WinSCP 6.5.6"), "WinSCP");
        assert_eq!(short_name("MakeMKV v1.18.4"), "MakeMKV");
        assert_eq!(short_name("7-Zip 25.01 (x64 edition)"), "7-Zip");
        assert_eq!(short_name("VLC media player"), "VLC media player");
        assert_eq!(
            short_name("Microsoft Visual Studio Code (User)"),
            "Microsoft Visual Studio Code"
        );
        assert_eq!(short_name("1Password"), "1Password");
    }

    #[test]
    fn a_runs_logs_are_zipped_without_the_snapshots() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("out");
        std::fs::create_dir_all(out.join("logs")).unwrap();
        std::fs::create_dir_all(out.join("snap")).unwrap();
        std::fs::write(out.join("transcript.log"), "transcript").unwrap();
        std::fs::write(out.join("results.json"), "[]").unwrap();
        std::fs::write(out.join("logs").join("App_Install.log"), "msi log").unwrap();
        std::fs::write(out.join("snap").join("before.txt"), "big").unwrap();
        let docs = tmp.path().join("Documentation");
        let collect = |stamp: &str| collect_logs(&out, &docs, stamp, LOG_LIMITS).unwrap();
        assert_eq!(collect("1"), Some(("test-logs/test-1.zip".into(), 3)));
        let open =
            |rel: &str| zip::ZipArchive::new(std::fs::File::open(docs.join(rel)).unwrap()).unwrap();
        let mut z = open("test-logs/test-1.zip");
        let mut names: Vec<String> = z.file_names().map(|n| n.unwrap().to_string()).collect();
        names.sort();
        assert_eq!(
            names,
            ["logs/App_Install.log", "results.json", "transcript.log"]
        );
        let mut text = String::new();
        std::io::Read::read_to_string(&mut z.by_name("logs/App_Install.log").unwrap(), &mut text)
            .unwrap();
        assert_eq!(text, "msi log");

        // A second run in the same minute does not overwrite the first one's logs.
        assert_eq!(collect("1").unwrap().0, "test-logs/test-1-2.zip");
        assert_eq!(collect("1").unwrap().0, "test-logs/test-1-3.zip");
        assert_eq!(collect("2").unwrap().0, "test-logs/test-2.zip");

        // An installer that fills its logs does not fill the share: the end of a long log is
        // kept, and what went over is named.
        std::fs::write(out.join("logs").join("App_Install.log"), "0123456789").unwrap();
        std::fs::write(out.join("logs").join("Z.log"), "zz").unwrap();
        let small = LogLimits {
            file: 4,
            total: 10,
            files: 3,
        };
        let (rel, n) = collect_logs(&out, &docs, "3", small).unwrap().unwrap();
        assert_eq!(n, 3);
        let mut z = open(&rel);
        let mut read = |name: &str| {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut z.by_name(name).unwrap(), &mut text).unwrap();
            text
        };
        assert_eq!(read("logs/App_Install.log"), "6789");
        let left_out = read("left-out.txt");
        assert!(
            left_out.contains("App_Install.log: only the end"),
            "{left_out}"
        );
        assert!(left_out.contains("transcript.log: left out"), "{left_out}");

        // Nothing logged: no zip.
        let empty = tmp.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert_eq!(collect_logs(&empty, &docs, "4", LOG_LIMITS).unwrap(), None);
        assert!(!docs.join("test-logs").join("test-4.zip").exists());
    }

    #[test]
    fn runs_are_appended_and_reach_the_report() {
        let tmp = tempfile::tempdir().unwrap();
        let company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        let p = PackagePath::new(&company.root, "V", "App", "1.0").unwrap();
        let project = adtwrap_types::Project::new(adtwrap_types::App::new("V", "App", "1.0"));
        let pd = p.create(project, docs::NOTES_TEMPLATE).unwrap();
        let info = DocsInfo {
            package_name: "V_App_1.0".into(),
            date: "2026-10-17".into(),
            packager: "a".into(),
            machine: "m".into(),
            generator: "adtwrap test".into(),
            psadt_version: "4.1.8".into(),
            psadt_source: "local module".into(),
            template: "builtin".into(),
            intune: false,
            sccm: false,
            workspaceone: false,
            content_share: None,
            intunewin: String::new(),
            workspaceone_zip: String::new(),
            workspaceone_detect: String::new(),
            detect_script: "Detect-App.ps1".into(),
            log_path: r"C:\Windows\Logs\Software".into(),
            warnings: vec![],
            tests: vec![],
            installers: vec![],
            approval: None,
            changes: None,
        };
        std::fs::create_dir_all(p.release()).unwrap();
        std::fs::write(
            p.release().join(REPORT_INFO),
            serde_json::to_string(&info).unwrap(),
        )
        .unwrap();
        let run = TestRun {
            when: "2026-10-17 10:00".into(),
            place: "Windows Sandbox".into(),
            kind: "Install".into(),
            mode: "Silent".into(),
            exit_code: 0,
            detection: "installed".into(),
            seconds: Some(12.5),
            footprint: None,
            check: None,
            screenshot: None,
            suggestions: Vec::new(),
            uninstall_entries: Vec::new(),
            programs: Vec::new(),
            logs: None,
        };
        record(&p, std::slice::from_ref(&run)).unwrap();
        let left = "+\tF\tC:\\ProgramData\\Leftover\\x.txt\t1|2\n";
        let uninstall = TestRun {
            kind: "Uninstall".into(),
            detection: "not installed".into(),
            footprint: Some(footprint::build(
                &footprint::parse(left),
                &Ignore::builtin(),
                true,
            )),
            ..run.clone()
        };
        record(&p, &[run, uninstall]).unwrap();
        refresh_report(&pd, &p).unwrap();
        assert_eq!(test_runs(&pd.root, &company).len(), 3);
        let report =
            std::fs::read_to_string(p.documentation().join("PACKAGING-REPORT.md")).unwrap();
        assert!(
            report.contains("| Windows Sandbox | Install | Silent | 0 | installed |"),
            "{report}"
        );
        assert!(
            report.contains("| Uninstall | Silent | 0 | not installed | left behind ✗ |"),
            "{report}"
        );
        assert!(
            report.contains(r"- + files: `C:\ProgramData\Leftover\x.txt`"),
            "{report}"
        );
    }

    #[test]
    fn checks_go_into_the_steps() {
        let base = [
            Step::previous("Install", "Silent"),
            Step::new("Install", "Silent"),
            Step::new("Uninstall", "Silent"),
        ];
        let all = [
            Check::CloseRunning,
            Check::UninstallMissing,
            Check::Launch,
            Check::Repair,
            Check::Reinstall,
            Check::NewLogon,
        ];
        let steps = with_checks(&base, &all, true).unwrap();
        let names: Vec<String> = steps
            .iter()
            .map(|s| format!("{}:{}", s.kind, s.check.as_deref().unwrap_or("")))
            .collect();
        assert_eq!(
            names,
            [
                "Uninstall:uninstall_missing",
                "Install:",
                "Install:",
                "Install:reinstall",
                "Repair:repair",
                "Launch:launch",
                "Install:close_running",
                "NewLogon:new_logon",
                "Uninstall:",
            ]
        );
        // A new logon needs someone signed in, not the footprint.
        assert!(with_checks(&base, &[Check::NewLogon], false).is_ok());
        assert!(Check::NewLogon.needs_desktop());
        assert!(steps[1].previous && !steps[2].previous);
        // Checks that look for the app's program need the footprint; others need an install.
        assert!(with_checks(&base, &[Check::Launch], false).is_err());
        assert!(
            with_checks(
                &[Step::new("Uninstall", "Silent")],
                &[Check::Reinstall],
                true
            )
            .is_err()
        );
        assert_eq!(
            with_checks(
                &[Step::new("Uninstall", "Silent")],
                &[Check::UninstallMissing],
                false
            )
            .unwrap()
            .len(),
            2
        );
    }

    #[test]
    fn checks_are_judged() {
        let result = |check: &str, exit_code: i64| StepResult {
            exit_code,
            detection: "not installed".into(),
            check: Some(check.into()),
            ..step("Uninstall", 1)
        };
        assert!(
            judge_check(&result("uninstall_missing", 1605), None)
                .unwrap()
                .passed
        );
        assert!(
            !judge_check(&result("uninstall_missing", 60001), None)
                .unwrap()
                .passed
        );
        assert!(judge_check(&result("reinstall", 0), None).unwrap().passed);
        let mut repair = result("repair", 0);
        assert!(
            !judge_check(&repair, None).unwrap().passed,
            "no finding is a failure"
        );
        repair.check_passed = Some(true);
        repair.check_detail = Some("the repair put it back".into());
        let c = judge_check(&repair, None).unwrap();
        assert!(c.passed);
        assert_eq!(c.name, "Repair puts a removed program back");
        repair.exit_code = 1603;
        assert!(!judge_check(&repair, None).unwrap().passed);
        assert!(
            judge_check(
                &StepResult {
                    check: None,
                    ..repair
                },
                None
            )
            .is_none()
        );
    }

    #[cfg(windows)]
    #[test]
    fn only_a_steps_own_screenshot_reaches_the_documentation() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("out");
        std::fs::create_dir(&out).unwrap();
        let shot = b"\x89PNG\r\n\x1a\nshot";
        std::fs::write(out.join("screenshot-2.png"), shot).unwrap();
        let secret = tmp.path().join("secret.txt");
        std::fs::write(&secret, "secret").unwrap();
        let docs = tmp.path().join("Documentation");
        let ignore = Ignore::default();
        let rec = Recording {
            earlier: None,
            when: "2026-10-17 10:00",
            place: "Windows Sandbox",
            out: Some(&out),
            ignore: &ignore,
            docs: &docs,
        };
        let kept = |screenshot: &str| {
            let r = StepResult {
                screenshot: Some(screenshot.into()),
                ..step("Launch", 2)
            };
            to_run(r, &rec, &mut |_| {}).screenshot
        };
        for bad in [
            secret.to_str().unwrap(),
            r"\\server\share\secret.txt",
            r"..\secret.txt",
            r".\screenshot-2.png",
            "secret.txt",
            "screenshot-3.png",
            "screenshot-2.png:hidden",
        ] {
            assert_eq!(kept(bad), None, "{bad}");
        }
        assert!(!docs.exists());
        let path = kept("screenshot-2.png").unwrap();
        assert_eq!(path, "screenshots/test-202610171000-2.png");
        assert_eq!(std::fs::read(docs.join(path)).unwrap(), shot);

        // What is no picture stays out, and nothing is written through a link.
        std::fs::write(out.join("screenshot-2.png"), "MZ").unwrap();
        assert_eq!(kept("screenshot-2.png"), None);
        std::fs::write(out.join("screenshot-2.png"), shot).unwrap();
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::remove_dir_all(docs.join("screenshots")).unwrap();
        let made = std::process::Command::new("cmd.exe")
            .args(["/c", "mklink", "/J"])
            .arg(docs.join("screenshots"))
            .arg(&elsewhere)
            .output()
            .unwrap();
        assert!(made.status.success());
        assert_eq!(kept("screenshot-2.png"), None);
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
    }

    #[test]
    fn only_a_log_folder_on_this_computer_is_followed() {
        let follow = |p: &str| followed_logs(Some(p.into()), &mut |_| {});
        assert_eq!(follow(r"D:\Logs\App"), PathBuf::from(r"D:\Logs\App"));
        let default = followed_logs(None, &mut |_| {});
        for bad in [
            r"\\host\x",
            "//host/x",
            r"\\?\UNC\host\x",
            r"C:\..\..\x",
            "$envTemp",
            r"C:logs",
            "å:",
            "",
        ] {
            assert_eq!(follow(bad), default, "{bad}");
        }
    }

    #[test]
    fn earlier_sandbox_runs_are_removed_and_nothing_else() {
        let root = tempfile::tempdir().unwrap();
        let run = |name: &str| {
            let dir = root.path().join(name);
            std::fs::create_dir_all(dir.join("run")).unwrap();
            std::fs::write(dir.join("run").join("run.ps1"), "").unwrap();
            dir
        };
        let runs: Vec<PathBuf> = (1..=4).map(|n| run(&format!("7-Zip_24.09-{n}"))).collect();
        // Not runs: another folder, and one named like a run without its layout.
        let other = root.path().join("Keep");
        let unlike = root.path().join("Notes-2024");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::create_dir_all(&unlike).unwrap();

        // Young runs stay, however many there are.
        prune_sandbox_runs(root.path(), 2, std::time::Duration::from_secs(3600));
        assert!(runs.iter().all(|r| r.is_dir()));

        prune_sandbox_runs(root.path(), 2, std::time::Duration::ZERO);
        assert_eq!(runs.iter().filter(|r| r.is_dir()).count(), 2);
        assert!(other.is_dir() && unlike.is_dir());
    }

    #[test]
    fn sandbox_folder_rules() {
        assert!(check_sandbox_root(Path::new(r"D:\Sandbox")).is_ok());
        assert!(check_sandbox_root(Path::new(r"C:\Users\a\.adtwrap\sandbox")).is_ok());
        for bad in [
            r"C:\Users\a\AppData\Local\adtwrap",
            r"\server\share\sandbox",
            r"relative\folder",
        ] {
            assert!(check_sandbox_root(Path::new(bad)).is_err(), "{bad}");
        }
        let mut s = Settings::default();
        assert_eq!(sandbox_root(&s).unwrap(), default_sandbox_root());
        s.paths.sandbox = Some(r"E:\adtwrap-sandbox".into());
        assert_eq!(
            sandbox_root(&s).unwrap(),
            PathBuf::from(r"E:\adtwrap-sandbox")
        );
    }
}
