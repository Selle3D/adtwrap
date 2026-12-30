//! Prerequisites: an installer added to the package as one, filled in from what adtwrap
//! knows of common runtimes, and the checks that need the package's files.

use std::path::{Path, PathBuf};

use adtwrap_core::{FILES_DIR, ProjectDir};
use adtwrap_gen::docs::InstallerFile;
use adtwrap_inspect::{InstallerInfo, InstallerKind};
use adtwrap_types::{
    DetectionRule, Diagnostic, FileCheck, PREREQUISITES_DIR, Prerequisite, Project, RegistryCheck,
    VariantArch, VersionOp,
};

use crate::{Env, Error, Result, io};

/// An EXE smaller than this is most likely a web installer that downloads the rest.
const SMALL_EXE: u64 = 2 * 1024 * 1024;

/// Who signs Microsoft's runtimes.
const MICROSOFT: &str = "Microsoft Corporation";

/// WebView2's client in EdgeUpdate: its `pv` is the installed runtime's version.
const WEBVIEW2_KEY: &str =
    r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";

/// .NET's installers by the start of their names: the shared framework each installs.
const DOTNET: &[(&str, &str, &str)] = &[
    (
        "windowsdesktop-runtime-",
        "Microsoft.WindowsDesktop.App",
        ".NET Desktop Runtime",
    ),
    ("dotnet-runtime-", "Microsoft.NETCore.App", ".NET Runtime"),
    (
        "aspnetcore-runtime-",
        "Microsoft.AspNetCore.App",
        "ASP.NET Core Runtime",
    ),
];

fn arch(s: &str) -> Option<VariantArch> {
    match s {
        "x64" => Some(VariantArch::X64),
        "x86" => Some(VariantArch::X86),
        "arm64" => Some(VariantArch::Arm64),
        _ => None,
    }
}

fn arch_label(a: VariantArch) -> &'static str {
    match a {
        VariantArch::X64 => "x64",
        VariantArch::X86 => "x86",
        VariantArch::Arm64 => "Arm64",
    }
}

/// Which Microsoft runtime a file name is the installer of, for people.
fn microsoft_runtime(file_name: &str) -> Option<&'static str> {
    let lower = file_name.to_ascii_lowercase();
    if lower.starts_with("vc_redist.") && lower.ends_with(".exe") {
        Some("Visual C++ runtime")
    } else if lower.starts_with("microsoftedgewebview2runtimeinstaller") {
        Some("WebView2 runtime")
    } else if DOTNET.iter().any(|(p, _, _)| lower.starts_with(p)) {
        Some(".NET runtime")
    } else {
        None
    }
}

/// A runtime adtwrap knows, from its installer's name and version: how it installs
/// silently, where, and the rules that find it. A rule accepts a newer version, so a
/// computer that has one is left alone. `None` for anything else.
pub fn known(info: &InstallerInfo) -> Option<Prerequisite> {
    let lower = info.file_name.to_ascii_lowercase();
    let file = format!("{PREREQUISITES_DIR}\\{}", info.file_name);
    // VC_redist.x64.exe: Visual C++ 2015 and later share one runtime, version 14. The
    // DLLs are what apps load; the registry entry can lag behind them.
    if let Some(a) = lower
        .strip_prefix("vc_redist.")
        .and_then(|r| r.strip_suffix(".exe"))
        .and_then(arch)
    {
        let version = info
            .product_version
            .as_deref()
            .map(str::trim)
            .filter(|v| v.starts_with("14."))?;
        let name = info
            .product_name
            .as_deref()
            .map(|n| n.split(" - ").next().unwrap_or(n).trim())
            .filter(|n| !n.is_empty())
            .map_or_else(
                || format!("Microsoft Visual C++ Redistributable ({})", arch_label(a)),
                str::to_string,
            );
        // The 32-bit runtime goes to SysWOW64 on 64-bit Windows.
        let folder = match a {
            VariantArch::X86 => r"%SystemRoot%\SysWOW64",
            _ => r"%SystemRoot%\System32",
        };
        let dll = |name: &str| DetectionRule::File {
            path: folder.into(),
            file: name.into(),
            check: FileCheck::Version(VersionOp::GreaterThanOrEqual),
            value: Some(version.to_string()),
            wow6432: false,
        };
        return Some(Prerequisite {
            name,
            file,
            arguments: Some("/install /quiet /norestart".into()),
            only_on: (a != VariantArch::X86).then_some(a),
            detection: vec![dll("vcruntime140.dll"), dll("msvcp140.dll")],
            ..Default::default()
        });
    }
    // MicrosoftEdgeWebView2RuntimeInstallerX64.exe, the Evergreen Standalone Installer. Its
    // own version is the updater's, not the runtime's: any runtime will do, and it keeps
    // itself up to date.
    if let Some(a) = lower
        .strip_prefix("microsoftedgewebview2runtimeinstaller")
        .and_then(|r| r.strip_suffix(".exe"))
        .and_then(arch)
    {
        return Some(Prerequisite {
            name: "Microsoft Edge WebView2 Runtime".into(),
            file,
            arguments: Some("/silent /install".into()),
            only_on: Some(a),
            detection: vec![DetectionRule::Registry {
                hive: "HKLM".into(),
                key: WEBVIEW2_KEY.into(),
                value: Some("pv".into()),
                check: RegistryCheck::Version(VersionOp::GreaterThan),
                data: Some("0.0.0.0".into()),
                // EdgeUpdate is 32-bit: on 64-bit Windows it writes the 32-bit view.
                wow6432: a != VariantArch::X86,
            }],
            ..Default::default()
        });
    }
    // windowsdesktop-runtime-8.0.11-win-x64.exe: found by its folder, any patch from this
    // one on of the same major and minor version (they install side by side).
    for (prefix, framework, label) in DOTNET {
        let Some(rest) = lower
            .strip_prefix(prefix)
            .and_then(|r| r.strip_suffix(".exe"))
        else {
            continue;
        };
        let (version, a) = rest.split_once("-win-")?;
        let a = arch(a)?;
        let parts: Vec<&str> = version.split('.').collect();
        // A preview (9.0.0-rc.2) has no rule like this.
        if parts.len() != 3
            || !parts
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        {
            return None;
        }
        let root = if a == VariantArch::X86 {
            "if (${env:ProgramFiles(x86)}) { ${env:ProgramFiles(x86)} } else { $env:ProgramFiles }"
        } else {
            "$env:ProgramFiles"
        };
        let script = format!(
            "$want = [version]'{version}'\n$root = {root}\nGet-ChildItem -LiteralPath (Join-Path -Path $root -ChildPath 'dotnet\\shared\\{framework}') -Directory | Where-Object {{ $v = $_.Name -as [version]; $v -and $v.Major -eq $want.Major -and $v.Minor -eq $want.Minor -and $v -ge $want }}"
        );
        return Some(Prerequisite {
            name: format!("{label} {version} ({})", arch_label(a)),
            file,
            arguments: Some("/install /quiet /norestart".into()),
            only_on: (a != VariantArch::X86).then_some(a),
            detection: vec![DetectionRule::Script { script }],
            ..Default::default()
        });
    }
    None
}

/// What adtwrap proposes for an installer it does not know: an MSI is found by its
/// product code and version; an EXE gets its framework's silent switches, and its rules
/// are the packager's to write.
fn proposed(info: &InstallerInfo) -> Prerequisite {
    let name = info
        .product_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map_or_else(
            || {
                Path::new(&info.file_name)
                    .file_stem()
                    .map_or_else(|| info.file_name.clone(), |s| s.to_string_lossy().into())
            },
            str::to_string,
        );
    let mut p = Prerequisite {
        name,
        file: format!("{PREREQUISITES_DIR}\\{}", info.file_name),
        ..Default::default()
    };
    if info.kind == InstallerKind::Msi {
        // An x64 MSI does not install on 32-bit Windows; an x86 one installs everywhere.
        p.only_on = info
            .arch
            .as_deref()
            .and_then(arch)
            .filter(|a| *a != VariantArch::X86);
        if let Some(code) = &info.product_code {
            p.detection.push(DetectionRule::Msi {
                product_code: code.clone(),
                version: info.product_version.clone(),
                op: VersionOp::GreaterThanOrEqual,
            });
        }
    } else {
        p.arguments = info.framework.map(|f| f.install_args.to_string());
    }
    p
}

/// Copies `installer` into `Files\Prereqs` and adds it to the package as a prerequisite,
/// filled in from what adtwrap knows of it, optionally for one variant. Returns what it
/// did and what is left to the packager. A package an MSIX needs (`.appx`, `.msix`) goes
/// into the step that installs the MSIX instead: Windows takes them together.
pub fn add_prerequisite(
    project_dir: &Path,
    installer: &Path,
    variant: Option<&str>,
) -> Result<Vec<String>> {
    let pd = ProjectDir::open(project_dir)?;
    let _lock = crate::hold(&pd.root, &Env::current())?;
    let info = adtwrap_inspect::inspect(installer)?;
    if info.kind == InstallerKind::Msix {
        return crate::msix_deps::add(&pd, &info, installer, variant);
    }
    if !matches!(info.kind, InstallerKind::Exe | InstallerKind::Msi) {
        return Err(Error::Other(format!(
            "{} is not an EXE, an MSI or a package an MSIX needs; a prerequisite is installed by one",
            info.file_name
        )));
    }
    let is_known = known(&info);
    let mut p = is_known.clone().unwrap_or_else(|| proposed(&info));
    if let Some(v) = variant.map(str::trim).filter(|v| !v.is_empty()) {
        if pd.project.variant(v).is_none() {
            return Err(Error::Other(format!(
                "the package has no variant named `{v}`"
            )));
        }
        p.variant = Some(v.to_string());
    }
    if pd
        .project
        .prerequisites
        .iter()
        .any(|x| x.file.trim().eq_ignore_ascii_case(&p.file))
    {
        return Err(Error::Other(format!(
            "{} is a prerequisite of the package already",
            info.file_name
        )));
    }
    // The project file is checked first: the installer is copied only for a change that
    // can be written.
    let mut ed = adtwrap_core::edit::Editor::open(&pd.file())?;
    ed.push("prerequisites", &p)?;
    ed.finish()?;
    let mut changes = Vec::new();
    let copied = copy_in(&pd, &info, installer, &mut changes)?;
    if let Err(e) = ed.save() {
        if let Some(dest) = copied {
            let _ = std::fs::remove_file(dest);
        }
        return Err(e.into());
    }

    changes.push(format!(
        "added the prerequisite {}, installed {} where its rules do not find it",
        p.name,
        p.describe_where()
    ));
    for r in &p.detection {
        changes.push(format!("rule: {}", adtwrap_gen::docs::describe_rule(r)));
    }
    if p.detection.is_empty() {
        changes.push(
            "add a detection rule that finds it once it is installed; without one it would be installed again at every installation".into(),
        );
    }
    if !p.is_msi() && p.arguments().is_none() {
        changes.push(
            "add the arguments that install it without a window; the vendor's documentation names them".into(),
        );
    }
    let signer = info
        .signature
        .as_ref()
        .filter(|s| s.valid)
        .and_then(|s| s.signer.as_deref());
    match (is_known.is_some(), signer) {
        (true, Some(s)) if s == MICROSOFT => {}
        (true, _) => changes.push(format!(
            "{} is named like Microsoft's installer but is not signed by {MICROSOFT}: check where it comes from",
            info.file_name
        )),
        (false, None) => changes.push(format!(
            "{} has no valid signature: check where it comes from",
            info.file_name
        )),
        (false, Some(_)) => {}
    }
    Ok(changes)
}

/// Copies `installer` into `Files\Prereqs`. The copy's path, unless the same file was there
/// already.
pub(crate) fn copy_in(
    pd: &ProjectDir,
    info: &InstallerInfo,
    installer: &Path,
    changes: &mut Vec<String>,
) -> Result<Option<PathBuf>> {
    let dir = pd.files_dir().join(PREREQUISITES_DIR);
    let inside = adtwrap_core::project_inside(&pd.root);
    inside.create_dir_all(&dir).map_err(io(&dir))?;
    let dest = dir.join(&info.file_name);
    inside.check(&dest).map_err(io(&dest))?;
    if dest.exists() {
        let theirs = adtwrap_inspect::sha256_file(&dest).map_err(io(&dest))?;
        if !theirs.eq_ignore_ascii_case(&info.sha256) {
            return Err(Error::Other(format!(
                "another file named {} is in Files\\{PREREQUISITES_DIR} already",
                info.file_name
            )));
        }
        return Ok(None);
    }
    inside.copy_in(installer, &dest).map_err(io(&dest))?;
    changes.push(format!(
        "copied {} into Files\\{PREREQUISITES_DIR}",
        info.file_name
    ));
    Ok(Some(dest))
}

/// What only the package's files tell about its prerequisites: an EXE so small that it
/// likely downloads what it installs.
pub fn checks(project: &Project, root: &Path) -> Vec<Diagnostic> {
    let files = root.join(FILES_DIR);
    let mut out = Vec::new();
    for (i, p) in project.prerequisites.iter().enumerate() {
        if p.is_msi() {
            continue;
        }
        let Some(path) = adtwrap_core::join_inside(&files, p.file.trim()) else {
            continue;
        };
        if let Ok(meta) = std::fs::metadata(&path)
            && meta.is_file()
            && meta.len() < SMALL_EXE
        {
            out.push(Diagnostic::warning(
                format!("prerequisites[{i}].file"),
                format!(
                    "{} is only {} KB: an installer that small usually downloads what it installs, and the package must carry an offline installer",
                    p.file_name(),
                    meta.len() / 1024
                ),
            ));
        }
    }
    out
}

/// A prerequisite named like one of Microsoft's runtimes that Microsoft did not sign, as
/// the build finds its installers.
pub fn signer_checks(project: &Project, installers: &[InstallerFile]) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for (i, p) in project.prerequisites.iter().enumerate() {
        let Some(what) = microsoft_runtime(p.file_name()) else {
            continue;
        };
        let file = p.file.trim().replace('/', "\\");
        let Some(f) = installers
            .iter()
            .find(|f| f.file.eq_ignore_ascii_case(&file))
        else {
            continue;
        };
        if f.signature != "valid" || f.signer.as_deref() != Some(MICROSOFT) {
            out.push(Diagnostic::warning(
                format!("prerequisites[{i}].file"),
                format!(
                    "{} is named like Microsoft's {what} installer, but its signature is {} ({}); check where it comes from",
                    p.file_name(),
                    f.signature,
                    f.signer.as_deref().unwrap_or("no signer")
                ),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(file: &str, version: Option<&str>, name: Option<&str>) -> InstallerInfo {
        let mut i =
            InstallerInfo::new(InstallerKind::Exe, Path::new(file), 30 << 20, String::new());
        i.product_version = version.map(str::to_string);
        i.product_name = name.map(str::to_string);
        i
    }

    #[test]
    fn known_runtimes_install_silently_and_accept_a_newer_version() {
        let vc = known(&info(
            "VC_redist.x64.exe",
            Some("14.44.35211.0"),
            Some("Microsoft Visual C++ 2015-2022 Redistributable (x64) - 14.44.35211"),
        ))
        .unwrap();
        assert_eq!(
            vc.name,
            "Microsoft Visual C++ 2015-2022 Redistributable (x64)"
        );
        assert_eq!(vc.file, r"Prereqs\VC_redist.x64.exe");
        assert_eq!(vc.arguments(), Some("/install /quiet /norestart"));
        assert_eq!(vc.only_on, Some(VariantArch::X64));
        assert_eq!(vc.detection.len(), 2);
        assert!(matches!(
            &vc.detection[0],
            DetectionRule::File { path, file, check: FileCheck::Version(VersionOp::GreaterThanOrEqual), value: Some(v), .. }
                if path == r"%SystemRoot%\System32" && file == "vcruntime140.dll" && v == "14.44.35211.0"
        ));
        let x86 = known(&info("vc_redist.x86.exe", Some("14.44.35211.0"), None)).unwrap();
        assert_eq!(x86.only_on, None);
        assert!(
            matches!(&x86.detection[1], DetectionRule::File { path, .. } if path == r"%SystemRoot%\SysWOW64")
        );
        // Visual C++ 2013 and older are not this runtime.
        assert!(known(&info("vc_redist.x64.exe", Some("12.0.40664.0"), None)).is_none());

        let wv = known(&info(
            "MicrosoftEdgeWebView2RuntimeInstallerX64.exe",
            Some("1.3.315.17"),
            None,
        ))
        .unwrap();
        assert_eq!(wv.arguments(), Some("/silent /install"));
        assert!(matches!(
            &wv.detection[0],
            DetectionRule::Registry { value: Some(v), check: RegistryCheck::Version(VersionOp::GreaterThan), data: Some(d), wow6432: true, .. }
                if v == "pv" && d == "0.0.0.0"
        ));

        let net = known(&info(
            "windowsdesktop-runtime-8.0.11-win-x64.exe",
            None,
            None,
        ))
        .unwrap();
        assert_eq!(net.name, ".NET Desktop Runtime 8.0.11 (x64)");
        assert!(
            matches!(&net.detection[0], DetectionRule::Script { script } if script.contains("Microsoft.WindowsDesktop.App") && script.contains("[version]'8.0.11'"))
        );
        assert!(
            known(&info(
                "dotnet-runtime-9.0.0-rc.2.24473.5-win-x64.exe",
                None,
                None
            ))
            .is_none()
        );
        assert!(known(&info("setup.exe", Some("1.0"), None)).is_none());
    }

    #[test]
    fn a_prerequisite_is_added_once_with_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Project");
        let mut project = Project::new(adtwrap_types::App::new("V", "App", "1.0"));
        project.variants.push(adtwrap_types::Variant {
            name: "x64".into(),
            arch: Some(VariantArch::X64),
            ..Default::default()
        });
        ProjectDir::create(&root, project).unwrap();
        // Not a real runtime: a plain file named like an unknown EXE.
        let src = dir.path().join("tool-setup.exe");
        std::fs::write(&src, b"MZ not much of an installer").unwrap();

        assert!(add_prerequisite(&root, &src, Some("arm")).is_err());
        let changes = add_prerequisite(&root, &src, Some("x64")).unwrap();
        assert!(
            changes.iter().any(|c| c.contains("copied tool-setup.exe")),
            "{changes:?}"
        );
        assert!(
            changes.iter().any(|c| c.contains("add a detection rule")),
            "{changes:?}"
        );
        assert!(root.join(r"Files\Prereqs\tool-setup.exe").is_file());
        let pd = ProjectDir::open(&root).unwrap();
        assert_eq!(pd.project.prerequisites.len(), 1);
        assert_eq!(pd.project.prerequisites[0].file, r"Prereqs\tool-setup.exe");
        assert_eq!(pd.project.prerequisites[0].variant.as_deref(), Some("x64"));
        assert!(add_prerequisite(&root, &src, None).is_err(), "once");

        // Small: a web installer, most likely.
        let d = checks(&pd.project, &root);
        assert!(
            d.iter()
                .any(|d| d.location == "prerequisites[0].file" && d.message.contains("KB"))
        );
    }

    #[test]
    fn a_runtime_microsoft_did_not_sign_is_named() {
        let mut p = Project::new(adtwrap_types::App::new("V", "App", "1.0"));
        p.prerequisites.push(Prerequisite {
            file: r"Prereqs\VC_redist.x64.exe".into(),
            ..Default::default()
        });
        let file = |signature: &str, signer: Option<&str>| InstallerFile {
            file: r"Prereqs\VC_redist.x64.exe".into(),
            sha256: "00".into(),
            signer: signer.map(str::to_string),
            signature: signature.into(),
        };
        assert!(signer_checks(&p, &[file("valid", Some(MICROSOFT))]).is_empty());
        assert_eq!(signer_checks(&p, &[file("not signed", None)]).len(), 1);
        assert_eq!(
            signer_checks(&p, &[file("valid", Some("Someone"))]).len(),
            1
        );
    }
}
