//! Publishing to Configuration Manager: `Release\SCCM\Publish-SCCM.ps1`.
//!
//! The release sits on the company share, where anyone with write access could change the
//! script between the build and the moment a packager runs it with their own rights. So
//! the copy on the share is never run in place: adtwrap renders the script again from the
//! project and company settings, refuses when the share's copy differs (its Authenticode
//! signature block aside, which a signed build appends), and runs a copy from a folder only
//! the current user can write. That copy keeps the signature, for AllSigned machines.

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

/// The values to enter in the Intune admin center for `project`, with the file names a
/// build gives it; see [`adtwrap_gen::docs::intune_values`].
pub fn intune_values(
    settings: &Settings,
    project: &Project,
) -> Vec<adtwrap_gen::docs::IntuneValue> {
    let package_name = adtwrap_gen::package_name(&settings.package_pattern, &project.app);
    adtwrap_gen::docs::intune_values(
        project,
        &format!("{package_name}.intunewin"),
        &crate::build::detect_script_name(project),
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
    if without_signature(&on_share) != text {
        return Err(Error::Other(format!(
            "{} is not the script adtwrap generates for this package: it was changed after \
             the build, or the package or company settings changed since. Build the package \
             again before publishing.",
            built.display()
        )));
    }
    // The script hands the detection script to Configuration Manager, which runs it as
    // SYSTEM on every client: it must be the one adtwrap generates too.
    let detection = release
        .join("Detection")
        .join(crate::build::detect_script_name(&pd.project));
    let detect = std::fs::read_to_string(&detection).unwrap_or_default();
    if without_signature(&detect) != adtwrap_gen::detect::render(&pd.project, &env.generator) {
        return Err(Error::Other(format!(
            "{} is not the detection script adtwrap generates for this package. Build the \
             package again before publishing.",
            detection.display()
        )));
    }
    let dir = tempfile::Builder::new()
        .prefix("adtwrap-sccm-")
        .tempdir()
        .map_err(io(std::env::temp_dir()))?;
    let script = dir.path().join(SCCM_SCRIPT);
    std::fs::write(&script, &on_share).map_err(io(&script))?;
    Ok(SccmScript {
        _dir: dir,
        script,
        release,
    })
}

/// `script` without the signature block `Set-AuthenticodeSignature` appends: the lines from
/// `# SIG # Begin signature block` to `# SIG # End signature block` at the very end, when
/// every line between is `# ` and base64. Anything else (code, `#Requires`, a lone line
/// break) leaves the script as it is, so it is compared, and refused.
fn without_signature(script: &str) -> &str {
    const BEGIN: &str = "# SIG # Begin signature block\r\n";
    const END: &str = "# SIG # End signature block\r\n";
    let Some(i) = script.rfind(BEGIN) else {
        return script;
    };
    let base64 = |l: &str| {
        l.strip_prefix("# ").is_some_and(|b| {
            b.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'='))
        })
    };
    let only_base64 = script[i..]
        .strip_prefix(BEGIN)
        .and_then(|b| b.strip_suffix(END))
        .is_some_and(|b| {
            b.is_empty()
                || b.strip_suffix("\r\n")
                    .is_some_and(|b| b.split("\r\n").all(base64))
        });
    if script[..i].ends_with('\n') && only_base64 {
        // The block goes after an empty line the signing adds.
        let body = &script[..i];
        body.strip_suffix("\r\n")
            .filter(|b| b.ends_with("\r\n"))
            .unwrap_or(body)
    } else {
        script
    }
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
        let err = sccm_script_to_run(&settings, &company, &made.project_dir, &env)
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("detection script"), "{err}");
        let detection = release
            .join("Detection")
            .join(crate::build::detect_script_name(&project));
        let detect = adtwrap_gen::detect::render(&project, &env.generator);
        std::fs::create_dir_all(detection.parent().unwrap()).unwrap();
        std::fs::write(&detection, &detect).unwrap();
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

        // A signed build: the signature block is set aside for the check and kept in the
        // copy that runs. Code after the block is not a signature.
        let block = "# SIG # Begin signature block\r\n# MIIx\r\n# SIG # End signature block\r\n";
        for signed in [format!("{text}\r\n{block}"), format!("{text}{block}")] {
            std::fs::write(&built, &signed).unwrap();
            let run = sccm_script_to_run(&settings, &company, &made.project_dir, &env).unwrap();
            assert_eq!(std::fs::read_to_string(&run.script).unwrap(), signed);
        }
        std::fs::write(&built, format!("{text}{block}iex 'calc'\r\n")).unwrap();
        assert!(sccm_script_to_run(&settings, &company, &made.project_dir, &env).is_err());
        std::fs::write(&built, format!("{text}iex 'calc'\r\n{block}")).unwrap();
        assert!(sccm_script_to_run(&settings, &company, &made.project_dir, &env).is_err());
        // Nor is code inside something that looks like a block.
        let hidden =
            "# SIG # Begin signature block\r\niex 'calc'\r\n# SIG # End signature block\r\n";
        std::fs::write(&built, format!("{text}{hidden}")).unwrap();
        assert!(sccm_script_to_run(&settings, &company, &made.project_dir, &env).is_err());
        let lone_cr =
            "# SIG # Begin signature block\r\n# x\riex 'calc'\r\n# SIG # End signature block\r\n";
        std::fs::write(&built, format!("{text}{lone_cr}")).unwrap();
        assert!(sccm_script_to_run(&settings, &company, &made.project_dir, &env).is_err());
        for odd in [
            "# SIG # Begin signature block\r\n#Requires -Modules Evil\r\n# SIG # End signature block\r\n",
            "# SIG # Begin signature block\r\niex 'calc'# SIG # End signature block\r\n",
        ] {
            std::fs::write(&built, format!("{text}{odd}")).unwrap();
            assert!(sccm_script_to_run(&settings, &company, &made.project_dir, &env).is_err());
        }

        // The detection script, signed or not, must be the generated one as well.
        std::fs::write(&built, &text).unwrap();
        std::fs::write(&detection, format!("{detect}\r\n{block}")).unwrap();
        sccm_script_to_run(&settings, &company, &made.project_dir, &env).unwrap();
        std::fs::write(&detection, detect.replace("exit 0", "iex 'calc'; exit 0")).unwrap();
        assert!(sccm_script_to_run(&settings, &company, &made.project_dir, &env).is_err());
    }
}
