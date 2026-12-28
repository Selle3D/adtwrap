//! A Windows Sandbox session: one sandbox kept running while the packager goes step by
//! step (install an earlier version, install this one, try the app by hand, uninstall), with
//! every step recorded like a test run. The session is kept in the packager's own
//! `%APPDATA%\adtwrap\session.json`, so a window that was closed and opened again can carry on
//! with it, and not in the sandbox folder, which can be one that others may write to.

use std::path::{Path, PathBuf};

use adtwrap_gen::docs::TestRun;
use adtwrap_runner::{SandboxSession, Step};
use adtwrap_workspace::{Company, Settings};
use serde::{Deserialize, Serialize};

use crate::test::{Recording, Target, footprint_ignore, to_run, when};
use crate::{Env, Error, Log, Result, io};

pub const SESSION_FILE: &str = "session.json";

/// How a session starts.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionOptions {
    /// Give the sandbox network access (off by default).
    #[serde(default)]
    pub networking: bool,
    /// An earlier built version to have at hand (its version folder), for "Install earlier
    /// version".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    /// Record what every step changes (on unless turned off).
    #[serde(default = "yes")]
    pub footprint: bool,
}

fn yes() -> bool {
    true
}

/// One step of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStep {
    InstallPrevious,
    Install,
    Uninstall,
    Repair,
    /// Check detection only.
    Detect,
    /// Record what differs from the start now, e.g. after trying the app by hand.
    Changes,
    /// Start the app on the sandbox desktop, check it keeps running, take a screenshot.
    Launch,
}

impl SessionStep {
    fn step(self, mode: &str) -> Step {
        match self {
            Self::InstallPrevious => Step::previous("Install", mode),
            Self::Install => Step::new("Install", mode),
            Self::Uninstall => Step::new("Uninstall", mode),
            Self::Repair => Step::new("Repair", mode),
            Self::Detect => Step::new("Detect", mode),
            Self::Changes => Step::new("Snapshot", mode),
            Self::Launch => Step::checked("Launch", mode, "launch"),
        }
    }
}

/// The running session, as saved.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub sandbox: SandboxSession,
    pub project_dir: PathBuf,
    /// `Vendor App Version`, for the window to show.
    pub package: String,
    pub previous: Option<String>,
    pub footprint: bool,
    /// When it started; every step is recorded under this time, so the report shows the
    /// session as one run.
    pub when: String,
}

/// A session and whether its sandbox still runs.
#[derive(Debug, Clone, Serialize)]
pub struct SessionStatus {
    #[serde(flatten)]
    pub session: Session,
    pub alive: bool,
}

/// Where the session is kept. It names a folder that is emptied for the next build, so it
/// lies where only the packager can write.
#[cfg(not(test))]
fn file(_: &Settings) -> PathBuf {
    adtwrap_workspace::app_data().join(SESSION_FILE)
}
/// In a test, the test's own folder.
#[cfg(test)]
fn file(settings: &Settings) -> PathBuf {
    let own = settings.paths.sandbox.clone();
    own.expect("a folder of the test's own").join(SESSION_FILE)
}

fn save(settings: &Settings, s: &Session) -> Result<()> {
    let path = file(settings);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io(dir))?;
    }
    std::fs::write(
        &path,
        serde_json::to_string_pretty(s).expect("session serialises"),
    )
    .map_err(io(&path))
}

fn load(settings: &Settings) -> Option<Session> {
    let text = std::fs::read_to_string(file(settings)).ok()?;
    serde_json::from_str(&text).ok()
}

/// The saved session, if there is one. A session whose sandbox has gone (closed by hand,
/// or the computer restarted) is reported with `alive` false until it is ended.
pub fn session_status(settings: &Settings) -> Option<SessionStatus> {
    let session = load(settings)?;
    let alive = session.sandbox.alive();
    Some(SessionStatus { session, alive })
}

/// Starts a session for the package at `project_dir`: a sandbox with this build (and the
/// earlier version, when given) mapped, its window open, and the machine recorded before
/// the first step.
pub fn session_start(
    settings: &Settings,
    company: &Company,
    project_dir: &Path,
    opts: &SessionOptions,
    env: &Env,
    log: Log<'_>,
) -> Result<SessionStatus> {
    if let Some(s) = session_status(settings).filter(|s| s.alive) {
        return Err(Error::Other(format!(
            "a sandbox session for {} is already running; end it first",
            s.session.package
        )));
    }
    let t = Target::open(company, project_dir, log)?;
    let previous = opts.previous.clone().filter(|v| !v.trim().is_empty());
    let earlier = previous.as_deref().map(|v| t.earlier(v)).transpose()?;
    let plan = t.prepare_sandbox(
        settings,
        &[],
        earlier.as_ref(),
        (opts.networking, opts.footprint),
        env,
        log,
    )?;
    let sandbox = SandboxSession::start(&plan, log)?;
    let app = &t.pd.project.app;
    let session = Session {
        sandbox,
        project_dir: t.pd.root.clone(),
        package: format!("{} {} {}", app.vendor, app.name, app.version),
        previous,
        footprint: opts.footprint,
        when: when(env),
    };
    save(settings, &session)?;
    Ok(SessionStatus {
        session,
        alive: true,
    })
}

/// Runs one step in the session's sandbox, records it and refreshes the report.
pub fn session_step(
    settings: &Settings,
    company: &Company,
    step: SessionStep,
    mode: &str,
    log: Log<'_>,
) -> Result<TestRun> {
    let mut session = load(settings)
        .ok_or_else(|| Error::Other("no sandbox session is running; start one first".into()))?;
    if step == SessionStep::InstallPrevious && session.previous.is_none() {
        return Err(Error::Other(
            "this session has no earlier version; start a session with one".into(),
        ));
    }
    let t = Target::open(company, &session.project_dir, log)?;
    // Held while the step runs and is recorded, so a command-line step does not write
    // into a package a colleague has open.
    let lock = crate::hold(&t.pd.root, &crate::Env::current())?;
    let ignore = footprint_ignore(company, &t.pd.project);
    let r = session.sandbox.run_step(&step.step(mode), log)?;
    save(settings, &session)?;
    // The step just run, by the host's count: `r.number` is what the sandbox wrote.
    let out = session.sandbox.out(session.sandbox.steps);
    let docs = t.package.documentation();
    let rec = Recording {
        earlier: session.previous.as_deref(),
        when: &session.when,
        place: "Windows Sandbox session",
        out: Some(&out),
        ignore: &ignore,
        docs: &docs,
    };
    let run = to_run(r, &rec, log);
    lock.still_held()?;
    t.record(std::slice::from_ref(&run))?;
    Ok(run)
}

/// Puts the package's current build into the session's sandbox, for the next step.
pub fn session_update_package(settings: &Settings, company: &Company, log: Log<'_>) -> Result<()> {
    let session =
        load(settings).ok_or_else(|| Error::Other("no sandbox session is running".into()))?;
    let t = Target::open(company, &session.project_dir, log)?;
    session
        .sandbox
        .update_package(&t.release, t.detect.as_deref())?;
    log("adtwrap: the sandbox has the new build; the next step uses it");
    Ok(())
}

/// Opens the session's sandbox window again.
pub fn session_connect(settings: &Settings) -> Result<()> {
    let session = load(settings).ok_or_else(|| Error::Other("no sandbox session".into()))?;
    Ok(session.sandbox.connect()?)
}

/// Closes every open Windows Sandbox (see [`adtwrap_runner::stop_running_sandboxes`]) and
/// forgets this computer's session. Returns how many were closed and whether a sandbox
/// window is still open.
pub fn stop_sandboxes(settings: &Settings) -> Result<(usize, bool)> {
    let r = adtwrap_runner::stop_running_sandboxes()?;
    let path = file(settings);
    if path.exists() {
        std::fs::remove_file(&path).map_err(io(&path))?;
    }
    Ok(r)
}

/// Closes the session's sandbox and forgets the session.
pub fn session_end(settings: &Settings) -> Result<()> {
    if let Some(session) = load(settings) {
        session.sandbox.end()?;
    }
    let path = file(settings);
    if path.exists() {
        std::fs::remove_file(&path).map_err(io(&path))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_map_to_runner_steps() {
        assert_eq!(
            SessionStep::InstallPrevious.step("Silent"),
            Step::previous("Install", "Silent")
        );
        assert_eq!(SessionStep::Changes.step("Silent").kind, "Snapshot");
        let s: SessionStep = serde_json::from_str("\"install_previous\"").unwrap();
        assert_eq!(s, SessionStep::InstallPrevious);
    }

    #[test]
    fn a_saved_session_reads_back_and_ends() {
        let tmp = tempfile::tempdir().unwrap();
        let mut settings = Settings::default();
        settings.paths.sandbox = Some(tmp.path().join("sb"));
        assert!(session_status(&settings).is_none());
        let s = Session {
            sandbox: SandboxSession {
                id: "00000000-0000-0000-0000-000000000000".into(),
                work: tmp.path().join("sb").join("w"),
                steps: 2,
            },
            project_dir: tmp.path().join("Project"),
            package: "V App 1.0".into(),
            previous: Some("0.9".into()),
            footprint: true,
            when: "2026-10-17 10:00".into(),
        };
        save(&settings, &s).unwrap();
        let st = session_status(&settings).unwrap();
        assert!(!st.alive);
        assert_eq!(st.session.sandbox.steps, 2);
        session_end(&settings).unwrap();
        assert!(session_status(&settings).is_none());
    }
}
