//! Publishing to Configuration Manager: `Release\SCCM\Publish-SCCM.ps1`.
//!
//! The release sits on the company share, where anyone with write access could change the
//! script between the build and the moment a packager runs it with their own rights. So
//! the copy on the share is never run: adtwrap renders the script again from the project
//! and company settings, refuses when the share's copy differs, and runs its own copy from
//! a folder only the current user can write.

use std::path::{Path, PathBuf};

use adtwrap_core::ProjectDir;
use adtwrap_types::Project;
use adtwrap_workspace::{Company, PackagePath, Settings};

use crate::{Env, Error, Result, io};

pub const SCCM_SCRIPT: &str = "Publish-SCCM.ps1";

/// The Configuration Manager script for `project`, exactly as a build writes it.
pub fn sccm_script(settings: &Settings, company: &Company, project: &Project, env: &Env) -> String {
    let package_name = adtwrap_gen::package_name(&settings.package_pattern, &project.app);
    let detect_name = crate::build::detect_script_name(project);
    let s = &company.config.sccm;
    adtwrap_gen::sccm::render(
        project,
        &adtwrap_gen::sccm::SccmInfo {
            package_name: &package_name,
            site_server: s.site_server.as_deref(),
            site_code: s.site_code.as_deref(),
            content_share: s.content_share.as_deref(),
            dp_groups: &s.dp_groups,
            detect_script: &detect_name,
            generator: &env.generator,
        },
    )
}

/// A checked copy of `Publish-SCCM.ps1`, ready to run as
/// `powershell.exe -File <script> -Release <release>`. The private folder is removed when
/// this is dropped, so keep it until the script has finished.
pub struct SccmScript {
    _dir: tempfile::TempDir,
    pub script: PathBuf,
    /// The package's `Release` folder on the share, for the script's `-Release`.
    pub release: PathBuf,
}

/// Renders the script for the package in `project_dir`, checks it against the copy the
/// build left in `Release\SCCM`, and writes it to a private temporary folder.
pub fn sccm_script_to_run(
    settings: &Settings,
    company: &Company,
    project_dir: &Path,
    env: &Env,
) -> Result<SccmScript> {
    let pd = ProjectDir::open(project_dir)?;
    let package = PackagePath::from_project_dir(&company.root, &pd.root).ok_or_else(|| {
        Error::Other(format!(
            "{} is not a Project folder inside {}",
            pd.root.display(),
            company.root.display()
        ))
    })?;
    let release = package.release();
    let built = release.join("SCCM").join(SCCM_SCRIPT);
    let Ok(on_share) = std::fs::read_to_string(&built) else {
        return Err(Error::Other(
            "build the package first (with Configuration Manager switched on)".into(),
        ));
    };
    let text = sccm_script(settings, company, &pd.project, env);
    if on_share != text {
        return Err(Error::Other(format!(
            "{} is not the script adtwrap generates for this package: it was changed after \
             the build, or the package or company settings changed since. Build the package \
             again before publishing.",
            built.display()
        )));
    }
    let dir = tempfile::Builder::new()
        .prefix("adtwrap-sccm-")
        .tempdir()
        .map_err(io(std::env::temp_dir()))?;
    let script = dir.path().join(SCCM_SCRIPT);
    std::fs::write(&script, &text).map_err(io(&script))?;
    Ok(SccmScript {
        _dir: dir,
        script,
        release,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NewRequest, new_package};

    #[test]
    fn only_an_untouched_script_is_run_and_never_from_the_share() {
        let tmp = tempfile::tempdir().unwrap();
        let mut company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        company.config.sccm.site_code = Some("CON".into());
        company.config.sccm.content_share = Some(r"\\cm01\Sources".into());
        let settings = Settings::default();
        let env = Env::fixed("A. Selle", "2026-10-18");
        let installer = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/7z2409-x64.msi");
        let made = new_package(
            &company,
            &NewRequest {
                installer: Some(installer),
                ..Default::default()
            },
            &env,
        )
        .unwrap();
        let release = made.project_dir.parent().unwrap().join("Release");
        let built = release.join("SCCM").join(SCCM_SCRIPT);

        assert!(sccm_script_to_run(&settings, &company, &made.project_dir, &env).is_err());

        let project = ProjectDir::open(&made.project_dir).unwrap().project;
        let text = sccm_script(&settings, &company, &project, &env);
        std::fs::create_dir_all(built.parent().unwrap()).unwrap();
        std::fs::write(&built, &text).unwrap();
        let run = sccm_script_to_run(&settings, &company, &made.project_dir, &env).unwrap();
        assert_eq!(run.release, release);
        assert!(!run.script.starts_with(&company.root));
        assert_eq!(std::fs::read_to_string(&run.script).unwrap(), text);
        let private = run.script.clone();
        drop(run);
        assert!(!private.exists(), "the private copy is removed");

        std::fs::write(
            &built,
            text.replace("Write-Output", "iex 'calc'; Write-Output"),
        )
        .unwrap();
        let err = sccm_script_to_run(&settings, &company, &made.project_dir, &env)
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("Build the package again"), "{err}");
    }
}
