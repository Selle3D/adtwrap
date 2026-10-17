//! Test runs of a built package, recorded in `Documentation\test-runs.json` and shown in the
//! packaging report.

use std::path::{Path, PathBuf};
use std::time::Duration;

use adtwrap_core::ProjectDir;
use adtwrap_gen::docs::{self, DocsInfo, TestRun};
use adtwrap_runner::Step;
use adtwrap_workspace::{Company, PackagePath, Settings};
use serde::{Deserialize, Serialize};

use crate::build::{REPORT_INFO, config_value, read_tests, write_text};
use crate::{Env, Error, Log, Result, io};

pub const TEST_RUNS: &str = "test-runs.json";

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
}

/// How long a sandbox run may take, boot included.
const SANDBOX_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// Runs the steps against `Release\PSADT`, records them and refreshes the report.
pub fn test(
    settings: &Settings,
    company: &Company,
    project_dir: &Path,
    opts: &TestOptions,
    env: &Env,
    log: Log<'_>,
) -> Result<Vec<TestRun>> {
    let pd = ProjectDir::open(project_dir)?;
    let package = PackagePath::from_project_dir(&company.root, &pd.root).ok_or_else(|| {
        Error::Other(format!(
            "{} is not a Project folder inside {}",
            pd.root.display(),
            company.root.display()
        ))
    })?;
    let release = package.release_psadt();
    let detect = detection_script(&package.release_detection());
    if detect.is_none() {
        log("adtwrap: no detection script in Release\\Detection; detection is not checked");
    }

    let mut previous_version: Option<String> = None;
    if opts.previous.is_some() && opts.place == Place::Local {
        return Err(Error::Other(
            "an earlier version can only be installed first in Windows Sandbox".into(),
        ));
    }
    let (results, place) = match opts.place {
        Place::Local => {
            let log_dir = PathBuf::from(
                config_value(company, &pd.project, "Toolkit", "LogPath")
                    .unwrap_or_else(|| r"C:\Windows\Logs\Software".into()),
            );
            let r =
                adtwrap_runner::run_local(&release, detect.as_deref(), &opts.steps, &log_dir, log)?;
            (r, "this machine")
        }
        Place::Sandbox => {
            if adtwrap_runner::sandbox_exe().is_none() {
                return Err(adtwrap_runner::Error::NoSandbox.into());
            }
            let name = adtwrap_gen::package_name("{name}_{version}", &pd.project.app);
            let root = sandbox_root(settings)?;
            let work = root.join(format!("{name}-{}", env.epoch));
            let mut steps = opts.steps.clone();
            let earlier = match opts.previous.as_deref().filter(|v| !v.trim().is_empty()) {
                Some(v) => {
                    let p = PackagePath {
                        version: v.to_string(),
                        ..package.clone()
                    };
                    if p.version == package.version {
                        return Err(Error::Other("the earlier version is this version".into()));
                    }
                    let rel = p.release_psadt();
                    if !rel.join(adtwrap_runner::LAUNCHER).is_file() {
                        return Err(Error::Other(format!(
                            "{v} has not been built; build it first to install it before this version"
                        )));
                    }
                    let mode = steps
                        .first()
                        .map_or("Silent".to_string(), |s| s.mode.clone());
                    steps.insert(0, Step::previous("Install", &mode));
                    log(&format!("adtwrap: {v} is installed first"));
                    Some((rel, detection_script(&p.release_detection()), v.to_string()))
                }
                None => None,
            };
            let plan = adtwrap_runner::prepare_sandbox(
                &release,
                detect.as_deref(),
                &steps,
                &work,
                opts.networking,
                earlier
                    .as_ref()
                    .map(|(r, d, _)| (r.as_path(), d.as_deref())),
            )?;
            log(&format!(
                "adtwrap: sandbox files in {}",
                plan.work.display()
            ));
            // Dialogs only show when someone can see them.
            let show = opts.keep_open
                || opts
                    .steps
                    .iter()
                    .any(|s| !s.mode.eq_ignore_ascii_case("Silent"));
            previous_version = earlier.map(|(_, _, v)| v);
            let r = adtwrap_runner::run_sandbox(
                &plan,
                adtwrap_runner::SandboxOptions {
                    keep_open: opts.keep_open,
                    show,
                },
                SANDBOX_TIMEOUT,
                log,
            )?;
            (r, "Windows Sandbox")
        }
    };

    let when = env
        .datetime
        .get(..16)
        .unwrap_or(&env.datetime)
        .replace('T', " ");
    let runs: Vec<TestRun> = results
        .into_iter()
        .map(|r| {
            let earlier = previous_version.as_deref().unwrap_or("earlier version");
            let kind = if r.previous {
                format!("{} {earlier} (earlier version)", r.kind)
            } else {
                r.kind
            };
            let detection = match &r.previous_detection {
                Some(d) => format!("{}; {earlier} {d}", r.detection),
                None => r.detection,
            };
            TestRun {
                when: when.clone(),
                place: place.into(),
                kind,
                mode: r.mode,
                exit_code: r.exit_code,
                detection,
            }
        })
        .collect();
    record(&package, &runs)?;
    refresh_report(&pd, &package)?;
    Ok(runs)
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

fn detection_script(dir: &Path) -> Option<PathBuf> {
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
    let mut all = read_tests(package);
    all.extend(runs.iter().cloned());
    let path = package.documentation().join(TEST_RUNS);
    std::fs::create_dir_all(package.documentation()).map_err(io(package.documentation()))?;
    write_text(
        &path,
        &serde_json::to_string_pretty(&all).expect("test runs serialise"),
    )
}

/// Rewrites PACKAGING-REPORT.md with the recorded runs, from what the last build saved.
fn refresh_report(pd: &ProjectDir, package: &PackagePath) -> Result<()> {
    let Ok(text) = std::fs::read_to_string(package.release().join(REPORT_INFO)) else {
        return Ok(());
    };
    let Ok(mut info) = serde_json::from_str::<DocsInfo>(&text) else {
        return Ok(());
    };
    info.tests = read_tests(package);
    write_text(
        &package.documentation().join("PACKAGING-REPORT.md"),
        &docs::packaging_report(&pd.project, &info)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
            content_share: None,
            intunewin: String::new(),
            detect_script: "Detect-App.ps1".into(),
            log_path: r"C:\Windows\Logs\Software".into(),
            warnings: vec![],
            tests: vec![],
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
        };
        record(&p, std::slice::from_ref(&run)).unwrap();
        record(&p, &[run]).unwrap();
        refresh_report(&pd, &p).unwrap();
        assert_eq!(test_runs(&pd.root, &company).len(), 2);
        let report =
            std::fs::read_to_string(p.documentation().join("PACKAGING-REPORT.md")).unwrap();
        assert!(
            report.contains("| Windows Sandbox | Install | Silent | 0 | installed |"),
            "{report}"
        );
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
