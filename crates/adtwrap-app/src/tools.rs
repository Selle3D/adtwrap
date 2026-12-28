//! A package's EXE setup run in Windows Sandbox for what it leaves behind rather than to
//! deploy it: the MSI it carries, unpacked, or an InstallShield answer file recorded while
//! someone goes through the setup on the sandbox desktop. Nothing runs on this computer;
//! what the setup wrote comes back into the package's Files folder.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use adtwrap_core::ProjectDir;
use adtwrap_workspace::{Company, Settings};

use crate::{Env, Error, Log, Result, io};

/// What to have the setup do in the sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SandboxTool {
    /// Unpack the MSI (or payload) it carries, without installing.
    Extract,
    /// Record an answer file (`setup.iss`) while someone goes through the setup.
    Record,
}

/// What came back.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ToolOutcome {
    /// The files that came back, relative to the Project folder.
    pub files: Vec<String>,
    /// The MSIs among them.
    pub msis: Vec<String>,
    pub exit_code: i64,
    /// What to do next, said once.
    pub note: String,
}

/// How long the setup may take; recording waits for someone to go through it.
const LIMIT: Duration = Duration::from_secs(45 * 60);

/// `STATUS_SYSTEM_INTEGRITY_POLICY_VIOLATION`, 0xC0E90002: Smart App Control or another code
/// integrity policy blocked a file.
const BLOCKED: i64 = 0xC0E9_0002_u32.cast_signed() as i64;

/// Runs the package's setup in Windows Sandbox to unpack it or record an answer file, and
/// copies what it wrote into Files: an unpacked setup into `Files\<setup>-unpacked`, an
/// answer file to `Files\setup.iss` beside the setup, where InstallShield looks for it when
/// it runs with `/s` alone.
pub fn sandbox_tool(
    settings: &Settings,
    company: &Company,
    project_dir: &Path,
    which: SandboxTool,
    cancel: &AtomicBool,
    log: Log<'_>,
) -> Result<ToolOutcome> {
    let pd = ProjectDir::open(project_dir)?;
    let _lock = crate::hold(&pd.root, &Env::current())?;
    let package = adtwrap_workspace::PackagePath::from_project_dir(&company.root, &pd.root)
        .ok_or_else(|| {
            Error::Other(format!(
                "{} is not a Project folder inside {}",
                pd.root.display(),
                company.root.display()
            ))
        })?;
    let source = pd.project.source.as_ref().ok_or_else(|| {
        Error::Other("the package has no installer recorded; import one first".into())
    })?;
    let installer = Path::new(&source.file)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let framework = source
        .framework
        .as_deref()
        .and_then(adtwrap_inspect::framework_by_name)
        .ok_or_else(|| {
            Error::Other("adtwrap does not know how this installer is made, so it cannot unpack it or record an answer file".into())
        })?;
    let (what, arguments, interactive) = match which {
        SandboxTool::Extract => (
            "Unpacking the setup",
            if framework.extract.is_empty() {
                return Err(Error::Other(format!(
                    "adtwrap knows no way to unpack a {} setup",
                    framework.name
                )));
            } else {
                framework.extract.iter().map(ToString::to_string).collect()
            },
            false,
        ),
        SandboxTool::Record => (
            "Recording an answer file",
            vec![
                framework
                    .record
                    .ok_or_else(|| {
                        Error::Other(format!(
                            "a {} setup does not record an answer file",
                            framework.name
                        ))
                    })?
                    .to_string(),
            ],
            true,
        ),
    };
    let files_dir = pd.files_dir();
    let dest = match which {
        SandboxTool::Extract => {
            let stem = Path::new(&installer)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("setup");
            files_dir.join(format!("{stem}-unpacked"))
        }
        SandboxTool::Record => files_dir.join("setup.iss"),
    };
    if dest.exists() {
        return Err(Error::Other(format!(
            "{} is there already; remove it first to make it again",
            dest.display()
        )));
    }

    let env = Env::current();
    let name = adtwrap_gen::package_name("{name}_{version}", &pd.project.app);
    let work = crate::test::sandbox_root(settings)?.join(format!("{name}-{}", env.epoch));
    let plan = adtwrap_runner::prepare_tool(
        &files_dir,
        &adtwrap_runner::Tool {
            what: what.into(),
            installer: installer.clone(),
            arguments,
            interactive,
        },
        &work,
        adtwrap_runner::Machine {
            // Nothing that is unpacked here has to fetch anything, and what a setup of
            // unknown origin does with a network is not known.
            networking: false,
            memory_mb: settings.sandbox.memory_mb.max(2048),
            smart_app_control_off: settings.sandbox.smart_app_control_off,
        },
    )?;
    log(&format!(
        "adtwrap: sandbox files in {}",
        plan.work.display()
    ));
    let results = adtwrap_runner::run_sandbox(
        &plan,
        adtwrap_runner::SandboxOptions {
            keep_open: false,
            show: interactive,
        },
        LIMIT,
        cancel,
        log,
    )?;
    let exit_code = results.first().map_or(-1, |r| r.exit_code);

    // What came back, into Files.
    let result = plan.out.join("result");
    let inside = package.inside();
    let mut files = Vec::new();
    match which {
        SandboxTool::Record => {
            let iss = result.join("setup.iss");
            if !iss.is_file() {
                return Err(Error::Other(format!(
                    "the setup ended with {exit_code} and wrote no answer file; go through the whole setup on the sandbox desktop"
                )));
            }
            if std::fs::symlink_metadata(&iss).map_or(u64::MAX, |m| m.len()) > MAX_ANSWERS {
                return Err(Error::Other(format!(
                    "the answer file is larger than {} MB and was left in {}",
                    MAX_ANSWERS >> 20,
                    result.display()
                )));
            }
            inside
                .copy_from(&adtwrap_core::Inside::new(&plan.out), &iss, &dest)
                .map_err(io(&dest))?;
            files.push(relative(&pd.root, &dest));
        }
        SandboxTool::Extract => {
            let setup = std::fs::metadata(files_dir.join(&installer)).map_or(0, |m| m.len());
            let limits = UnpackLimits {
                size: (setup * 20).max(4 << 30),
                files: 50_000,
            };
            files = take_unpacked(&plan.out, &result, &inside, &dest, limits, cancel)?
                .iter()
                .map(|f| relative(&pd.root, f))
                .collect();
            if files.is_empty() {
                return Err(Error::Other(match exit_code {
                    adtwrap_runner::TIMED_OUT => "the setup unpacked nothing and kept running, most likely with a window open; it needs another way to unpack it".into(),
                    BLOCKED => "Windows blocked a file in the setup (0xC0E90002) and nothing was unpacked; Smart App Control does that to unsigned files: turn it off for the sandbox in Settings → Test and sandbox and try again".into(),
                    _ => format!(
                        "the setup ended with {exit_code} and unpacked nothing; it may not carry an MSI, or need another way to unpack it"
                    ),
                }));
            }
        }
    }
    let msis: Vec<String> = files
        .iter()
        .filter(|f| f.to_ascii_lowercase().ends_with(".msi"))
        .cloned()
        .collect();
    let note = match (which, msis.as_slice()) {
        (SandboxTool::Record, _) => format!(
            "setup.iss is in Files beside {installer}; with /s alone InstallShield reads it from there"
        ),
        (SandboxTool::Extract, []) => format!(
            "{} file(s) unpacked into {}; no MSI among them",
            files.len(),
            relative(&pd.root, &dest)
        ),
        (SandboxTool::Extract, [one]) => format!(
            "The MSI is {one}; a package made from it with New package or Import installer is usually more reliable than the EXE"
        ),
        (SandboxTool::Extract, many) => format!(
            "{} MSIs unpacked ({}); the setup chains them, so check which ones it installs",
            many.len(),
            many.join(", ")
        ),
    };
    Ok(ToolOutcome {
        files,
        msis,
        exit_code,
        note,
    })
}

/// Most an answer file may hold.
const MAX_ANSWERS: u64 = 16 << 20;

/// What a setup may unpack into the package at most.
#[derive(Clone, Copy)]
struct UnpackLimits {
    size: u64,
    files: usize,
}

/// Copies what a setup unpacked (`result`, in the sandbox's `out`) to `dest` in `inside`, a
/// folder made now: the run took a while, and what someone put there meanwhile, a link among
/// others, is not written into. Nothing is left of it when it fails. The setup decides what is
/// unpacked, so there is a limit to it.
fn take_unpacked(
    out: &Path,
    result: &Path,
    inside: &adtwrap_core::Inside,
    dest: &Path,
    limits: UnpackLimits,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<Vec<PathBuf>> {
    if !result.is_dir() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    let mut size = 0u64;
    for entry in walkdir::WalkDir::new(result).min_depth(1) {
        let entry = entry.map_err(|e| Error::Other(e.to_string()))?;
        if !entry.file_type().is_file() {
            continue;
        }
        size += entry.metadata().map_or(0, |m| m.len());
        found.push(entry.into_path());
        if size > limits.size || found.len() > limits.files {
            return Err(Error::Other(format!(
                "the setup unpacked more than {} MB or {} files, far more than it can hold; they were left in {}",
                limits.size >> 20,
                limits.files,
                result.display()
            )));
        }
    }
    if found.is_empty() {
        return Ok(found);
    }
    inside.check(dest).map_err(io(dest))?;
    std::fs::create_dir(dest).map_err(io(dest))?;
    let source = adtwrap_core::Inside::new(out);
    let copied = found
        .iter()
        .map(|from| {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(Error::Other("cancelled".into()));
            }
            let to = dest.join(from.strip_prefix(result).expect("under the walk root"));
            let dir = to.parent().expect("in a folder");
            inside.create_dir_all(dir).map_err(io(dir))?;
            inside.copy_from(&source, from, &to).map_err(io(&to))?;
            Ok(to)
        })
        .collect::<Result<Vec<_>>>();
    if copied.is_err() {
        let _ = inside.remove_dir_all(dest);
    }
    copied
}

fn relative(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .map(PathBuf::from)
        .unwrap_or_else(|_| p.to_path_buf())
        .display()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::{App, Project, SourceInfo};
    use adtwrap_workspace::PackagePath;

    #[test]
    fn what_a_setup_unpacks_is_taken_within_limits_and_into_a_new_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("out");
        let result = out.join("result");
        std::fs::create_dir_all(result.join("sub")).unwrap();
        std::fs::write(result.join("a.msi"), "12345").unwrap();
        std::fs::write(result.join(r"sub\b.cab"), "12345").unwrap();
        let project = tmp.path().join("Project");
        std::fs::create_dir(&project).unwrap();
        let inside = adtwrap_core::Inside::new(&project);
        let dest = project.join("setup-unpacked");
        let go = AtomicBool::new(false);
        let take = |size, files, cancel: &AtomicBool| {
            take_unpacked(
                &out,
                &result,
                &inside,
                &dest,
                UnpackLimits { size, files },
                cancel,
            )
        };
        for (size, files) in [(9, 10), (100, 1)] {
            let err = take(size, files, &go).unwrap_err().to_string();
            assert!(err.contains("far more"), "{err}");
            assert!(!dest.exists());
        }
        assert!(take(100, 10, &AtomicBool::new(true)).is_err());
        assert!(!dest.exists(), "nothing is left of a cancelled one");
        assert_eq!(take(100, 10, &go).unwrap().len(), 2);
        assert_eq!(
            std::fs::read_to_string(dest.join(r"sub\b.cab")).unwrap(),
            "12345"
        );
        // A folder that came there meanwhile is left alone.
        assert!(take(100, 10, &go).is_err());
        assert!(dest.join("a.msi").is_file());
    }

    fn package(framework: Option<&str>) -> (tempfile::TempDir, Company, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let company = Company::init("Contoso", tmp.path()).unwrap();
        let p = PackagePath::new(tmp.path(), "Vendor", "Tool", "1.0").unwrap();
        let mut project = Project::new(App::new("Vendor", "Tool", "1.0"));
        project.source = framework.map(|f| SourceInfo {
            file: "setup.exe".into(),
            sha256: None,
            framework: Some(f.into()),
            product_code: None,
            upgrade_code: None,
            product_version: None,
            signer: None,
            shortcuts: Vec::new(),
            file_types: Vec::new(),
            properties: Default::default(),
        });
        let pd = p.create(project, "").unwrap();
        std::fs::create_dir_all(pd.files_dir()).unwrap();
        std::fs::write(pd.files_dir().join("setup.exe"), b"MZ").unwrap();
        (tmp, company, pd.root)
    }

    fn refused(framework: Option<&str>, which: SandboxTool) -> String {
        let (_tmp, company, dir) = package(framework);
        let cancel = AtomicBool::new(false);
        sandbox_tool(
            &Settings::default(),
            &company,
            &dir,
            which,
            &cancel,
            &mut |_| {},
        )
        .unwrap_err()
        .to_string()
    }

    /// What cannot work is said before any sandbox starts.
    #[test]
    fn a_setup_that_cannot_be_unpacked_or_recorded_is_refused_first() {
        assert!(refused(None, SandboxTool::Extract).contains("no installer recorded"));
        assert!(refused(Some("Unknown thing"), SandboxTool::Extract).contains("does not know"));
        assert!(refused(Some("NSIS"), SandboxTool::Extract).contains("no way to unpack a NSIS"));
        assert!(refused(Some("Inno Setup"), SandboxTool::Record).contains("does not record"));

        // What is there already is not written over.
        let (_tmp, company, dir) = package(Some("InstallShield"));
        std::fs::write(dir.join("Files").join("setup.iss"), "x").unwrap();
        let cancel = AtomicBool::new(false);
        let e = sandbox_tool(
            &Settings::default(),
            &company,
            &dir,
            SandboxTool::Record,
            &cancel,
            &mut |_| {},
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("is there already"), "{e}");
    }
}
