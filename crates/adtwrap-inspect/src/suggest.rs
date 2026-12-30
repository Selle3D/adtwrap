//! From an inspected installer to a starting project, with the source of every value.

use std::collections::BTreeMap;

use adtwrap_types::{
    Action, App, ApplicationType, Arch, DetectionRule, NameMatch, ParamValue, Phase,
    ProcessToClose, Project, SourceInfo, UpgradeRule, VersionOp,
};
use serde::Serialize;

use crate::{InstallerInfo, InstallerKind};

/// Where a proposed value came from, keyed by field path (`app.vendor`, `app.icon`, ...),
/// so a window can mark it and say so.
pub type Provenance = BTreeMap<String, String>;

#[derive(Debug, Clone, Serialize)]
pub struct Proposal {
    pub project: Project,
    pub provenance: Provenance,
    /// Fields the installer could not supply.
    pub missing: Vec<String>,
}

/// Proposes a project for `info`, whose file sits in `Files` under `file_name`.
pub fn suggest(info: &InstallerInfo) -> Proposal {
    let mut prov = Provenance::new();
    let mut missing = Vec::new();
    let is_msi = info.kind == InstallerKind::Msi;
    let is_msix = info.kind == InstallerKind::Msix;
    let is_exe = info.kind == InstallerKind::Exe;
    let src = |field: &str| match info.kind {
        InstallerKind::Msi => format!("MSI {field}"),
        InstallerKind::Msix => format!("MSIX manifest {field}"),
        InstallerKind::Exe => format!("EXE version info {field}"),
    };

    let vendor = info.manufacturer.clone().inspect(|_| {
        prov.insert(
            "app.vendor".into(),
            src(if is_msi {
                "Manufacturer"
            } else if is_msix {
                "PublisherDisplayName"
            } else {
                "CompanyName"
            }),
        );
    });
    let version = info
        .product_version
        .clone()
        .map(|v| short_version(&v))
        .inspect(|_| {
            prov.insert(
                "app.version".into(),
                src(if is_msix {
                    "Identity Version"
                } else if is_exe {
                    "ProductVersion or FileVersion"
                } else {
                    "ProductVersion"
                }),
            );
        });
    let name = info
        .product_name
        .clone()
        .map(|n| clean_name(&n, version.as_deref()))
        .inspect(|_| {
            prov.insert(
                "app.name".into(),
                src(if is_msix {
                    "DisplayName or Identity Name"
                } else {
                    "ProductName"
                }),
            );
        });
    // An EXE without version information still has a telling file name.
    let from_file = is_exe.then(|| name_from_file(&info.file_name)).flatten();
    let name = name.or_else(|| {
        let n = from_file.as_ref().map(|(n, _)| n.clone())?;
        prov.insert("app.name".into(), "file name".into());
        Some(n)
    });
    let version = version.or_else(|| {
        let v = from_file.as_ref().and_then(|(_, v)| v.clone())?;
        prov.insert("app.version".into(), "file name".into());
        Some(v)
    });
    for (field, value) in [
        ("app.vendor", &vendor),
        ("app.name", &name),
        ("app.version", &version),
    ] {
        if value.is_none() {
            missing.push(field.to_string());
        }
    }

    let mut app = App::new(
        vendor.unwrap_or_default(),
        name.unwrap_or_default(),
        version.unwrap_or_default(),
    );
    match info.arch.as_deref() {
        Some("x86") => app.arch = Arch::X86,
        Some("arm64") => app.arch = Arch::Arm64,
        Some(_) => app.arch = Arch::X64,
        None => missing.push("app.arch".into()),
    }
    if info.arch.is_some() {
        prov.insert(
            "app.arch".into(),
            if is_msi {
                format!(
                    "MSI summary Template {}",
                    info.template.as_deref().unwrap_or_default()
                )
            } else if is_msix {
                "MSIX manifest ProcessorArchitecture".into()
            } else {
                "EXE PE header (stub)".into()
            },
        );
    }
    // A 32-bit stub says little; a file name that says 64-bit says more.
    if is_exe && app.arch == Arch::X86 && says_64_bit(&info.file_name) {
        app.arch = Arch::X64;
        prov.insert(
            "app.arch".into(),
            "file name (the installer stub is 32-bit)".into(),
        );
    }
    if info.icon_png.is_some() {
        app.icon = Some("Assets/AppIcon.png".into());
        prov.insert(
            "app.icon".into(),
            info.icon_source.clone().unwrap_or_default(),
        );
    }

    let mut project = Project::new(app);
    project.source = Some(SourceInfo {
        file: info.file_name.clone(),
        sha256: Some(info.sha256.clone()),
        framework: if is_msix {
            Some("MSIX".into())
        } else {
            info.framework.map(|f| f.name.to_string())
        },
        product_code: info.product_code.clone(),
        upgrade_code: info.upgrade_code.clone(),
        product_version: info.product_version.clone(),
        // A name read from a signature that failed verification is whatever the
        // certificate claims; only a valid signature vouches for the publisher.
        signer: info
            .signature
            .as_ref()
            .filter(|s| s.valid)
            .and_then(|s| s.signer.clone()),
        shortcuts: info.shortcuts.clone(),
        file_types: info.file_types.clone(),
        properties: info.properties.clone(),
    });

    match info.kind {
        InstallerKind::Msi => msi_actions(info, &mut project, &mut prov),
        InstallerKind::Msix => msix_actions(info, &mut project, &mut prov),
        InstallerKind::Exe => exe_actions(info, &mut project, &mut prov),
    }

    // Installers that only install for the user who runs them (VS Code's "UserSetup",
    // Squirrel) are deployed in that user's context, without administrator rights.
    let user_setup = info.file_name.to_ascii_lowercase().contains("usersetup")
        || info.framework.is_some_and(|f| f.id == "squirrel");
    if is_exe && user_setup {
        // It registers itself in the user's own Uninstall key, where detection, run as
        // that user, looks.
        for r in &mut project.detection {
            if let DetectionRule::Registry { hive, key, .. } = r
                && key.contains("CurrentVersion\\Uninstall")
            {
                *hive = "HKCU".into();
            }
        }
        project.deployment.install_as = adtwrap_types::InstallAs::User;
        project.deployment.require_admin = false;
        prov.insert(
            "deployment.install_as".into(),
            "a per-user installer (file name or framework)".into(),
        );
    }

    // Processes to close: the executables an MSI installs, minus the obvious helpers. Only
    // some of a large suite's fit, so those people start come first.
    let procs: Vec<ProcessToClose> = by_use(info)
        .into_iter()
        .map(|e| {
            e.trim_end_matches(".exe")
                .trim_end_matches(".EXE")
                .to_string()
        })
        .filter(|n| !is_helper(n))
        .take(8)
        .map(ProcessToClose::Name)
        .collect();
    if !procs.is_empty() {
        prov.insert(
            "behaviour.processes_to_close".into(),
            if is_msix {
                "MSIX manifest Applications".into()
            } else {
                "MSI File table".into()
            },
        );
        project.behaviour.processes_to_close = procs;
    }

    Proposal {
        project,
        provenance: prov,
        missing,
    }
}

fn msi_actions(info: &InstallerInfo, project: &mut Project, prov: &mut Provenance) {
    project.install.push(
        Action::command(Phase::Main, "Start-ADTMsiProcess", "Install the MSI")
            .with("Action", "Install")
            .with("FilePath", info.file_name.as_str()),
    );
    prov.insert("install[0]".into(), "MSI".into());
    let mut extra: Vec<ParamValue> = Vec::new();
    let mut why: Vec<&str> = Vec::new();
    // Without ALLUSERS an MSI installs per user, and in the system context that is SYSTEM.
    if !matches!(
        info.properties.get("ALLUSERS").map(String::as_str),
        Some("1" | "2")
    ) {
        extra.push("ALLUSERS=1".into());
        why.push("the MSI does not set ALLUSERS");
    }
    // Advertised shortcuts can start a repair as the user; ordinary ones cannot.
    if info.shortcuts.iter().any(|s| s.advertised) {
        extra.push("DISABLEADVTSHORTCUTS=1".into());
        why.push("advertised shortcuts in the MSI Shortcut table");
    }
    if !extra.is_empty() {
        let install = &mut project.install[0];
        *install = std::mem::take(install).with("AdditionalArgumentList", ParamValue::Array(extra));
        prov.insert("install[0].AdditionalArgumentList".into(), why.join("; "));
    }
    if let Some(code) = &info.product_code {
        project.uninstall.push(
            Action::command(
                Phase::Main,
                "Start-ADTMsiProcess",
                "Uninstall by product code",
            )
            .with("Action", "Uninstall")
            .with("ProductCode", code.as_str()),
        );
        project.repair.push(
            Action::command(Phase::Main, "Start-ADTMsiProcess", "Repair by product code")
                .with("Action", "Repair")
                .with("ProductCode", code.as_str()),
        );
        project.detection.push(DetectionRule::Msi {
            product_code: code.clone(),
            version: info.product_version.clone(),
            op: VersionOp::GreaterThanOrEqual,
        });
        project.upgrade.push(UpgradeRule::Name {
            name: project.app.name.clone(),
            name_match: NameMatch::Contains,
            application_type: ApplicationType::Msi,
            older_than: Some(project.app.version.clone()),
            exe_arguments: None,
            description: None,
        });
        prov.insert(
            "upgrade[0]".into(),
            "MSI ProductName and ProductVersion".into(),
        );
        prov.insert("uninstall[0]".into(), "MSI ProductCode".into());
        prov.insert(
            "detection[0]".into(),
            "MSI ProductCode and ProductVersion".into(),
        );
    }
}

/// A PowerShell string in single quotes. Like `adtwrap_gen::ps::quote`: the tokenizer also
/// ends a string at the typographic single quotes, so those are doubled too.
fn ps_text(s: &str) -> String {
    const SINGLE_QUOTES: [char; 5] = ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'];
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if SINGLE_QUOTES.contains(&c) {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// Text for a `#` comment: on one line.
fn ps_comment(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// An MSIX is provisioned: installed for every user of the device, those who sign in later
/// too. Uninstall removes the provisioning and the copies users already have. Detection
/// looks for the provisioned package at this version or later.
fn msix_actions(info: &InstallerInfo, project: &mut Project, prov: &mut Provenance) {
    let Some(id) = &info.msix else {
        return;
    };
    let name = ps_text(&id.name);
    let version = ps_text(info.product_version.as_deref().unwrap_or("0.0.0.0"));
    project.install.push(Action {
        description: Some("Provision the MSIX for every user".into()),
        phase: Phase::Main,
        script: Some(format!(
            "try {{\n    Add-AppxProvisionedPackage -Online -PackagePath (Join-Path -Path $adtSession.DirFiles -ChildPath {}) -SkipLicense | Out-Null\n}}\ncatch {{\n    # 0x800B0109: the signer's certificate chains to a root the device does not trust.\n    if (\"$_\" -match '0x800b0109') {{\n        throw \"The device does not trust the MSIX's signer; deploy its certificate to Trusted People or Trusted Root first. $_\"\n    }}\n    throw\n}}",
            ps_text(&info.file_name)
        )),
        ..Action::default()
    });
    prov.insert("install[0]".into(), "MSIX".into());
    project.uninstall.push(Action {
        description: Some("Remove the MSIX for every user".into()),
        phase: Phase::Main,
        script: Some(format!(
            "Get-AppxProvisionedPackage -Online | Where-Object -Property DisplayName -EQ -Value {name} | Remove-AppxProvisionedPackage -Online | Out-Null\nGet-AppxPackage -AllUsers -Name {name} | Remove-AppxPackage -AllUsers"
        )),
        ..Action::default()
    });
    prov.insert("uninstall[0]".into(), "MSIX".into());
    project.detection.push(DetectionRule::Script {
        script: format!(
            "# The package provisioned at this version or later; {family}.\n$p = Get-AppxProvisionedPackage -Online | Where-Object {{ $_.DisplayName -eq {name} -and [System.Version]$_.Version -ge [System.Version]{version} }}\nif ($p) {{ 'Installed' }}",
            family = ps_comment(&id.family_name)
        ),
    });
    prov.insert("detection[0]".into(), "MSIX manifest Identity".into());
}

fn exe_actions(info: &InstallerInfo, project: &mut Project, prov: &mut Provenance) {
    let mut install = Action::command(
        Phase::Main,
        "Start-ADTProcess",
        "Run the installer silently",
    )
    .with("FilePath", info.file_name.as_str());
    if let Some(f) = info.framework
        && !f.install_args.is_empty()
    {
        install = install.with("ArgumentList", f.install_args);
        prov.insert("install[0]".into(), format!("{} silent switches", f.name));
    }
    project.install.push(install);

    // The uninstaller is found through Add/Remove Programs by name; the arguments are the
    // framework's, when it has known ones.
    let name = project.app.name.clone();
    if !name.is_empty() {
        let mut uninstall = Action::command(
            Phase::Main,
            "Uninstall-ADTApplication",
            "Uninstall through the registered uninstaller",
        )
        .with("Name", name.as_str())
        .with("ApplicationType", "EXE");
        if let Some(args) = info.framework.and_then(|f| f.uninstall_args) {
            uninstall = uninstall.with("ArgumentList", args);
        }
        project.uninstall.push(uninstall);
        prov.insert(
            "uninstall[0]".into(),
            "proposal; verify the uninstall string after a test install".into(),
        );
        project.detection.push(DetectionRule::Registry {
            hive: "HKLM".into(),
            key: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\<key written by the installer>".into(),
            value: Some("DisplayVersion".into()),
            check: adtwrap_types::RegistryCheck::Version(VersionOp::GreaterThanOrEqual),
            data: Some(project.app.version.clone()),
            wow6432: false,
        });
        prov.insert(
            "detection[0]".into(),
            "proposal; fill in the key after a test install".into(),
        );
    }
}

/// `24.09.00.0` → `24.09`; `3.0.21.0` → `3.0.21`. Trailing zero parts are noise in a
/// package name; the full version stays in the source record and detection.
fn short_version(v: &str) -> String {
    // `v1.18.4`, as some EXEs write it, is 1.18.4.
    let v = v.trim();
    let v = match v.strip_prefix(['v', 'V']) {
        Some(rest) if rest.starts_with(|c: char| c.is_ascii_digit()) => rest,
        _ => v,
    };
    let mut parts: Vec<&str> = v.split('.').collect();
    while parts.len() > 2 && parts.last().is_some_and(|p| p.chars().all(|c| c == '0')) {
        parts.pop();
    }
    if parts.len() == 3 && parts[2].chars().all(|c| c == '0') {
        parts.pop();
    }
    parts.join(".")
}

/// `7-Zip 24.09 (x64 edition)` → `7-Zip`: drop the version and arch noise vendors add.
fn clean_name(name: &str, version: Option<&str>) -> String {
    let mut n = name.to_string();
    for noise in [
        "(x64 edition)",
        "(x86 edition)",
        "(64-bit)",
        "(32-bit)",
        "(x64)",
        "(x86)",
        "x64",
        "64-bit",
    ] {
        n = n.replace(noise, "");
    }
    match version {
        Some(v) if v.contains('.') => n = n.replace(v, ""),
        // A version such as `2` is also part of other words (`Notes2`, `H264`).
        Some(v) => {
            n = n
                .split_whitespace()
                .filter(|w| w.trim_matches(['(', ')']) != v)
                .collect::<Vec<_>>()
                .join(" ");
        }
        None => {}
    }
    // A leftover version-looking word at the end goes too.
    // So do words that only introduced it: `PuTTY release 0.85`.
    let words: Vec<&str> = n.split_whitespace().collect();
    let keep = words
        .iter()
        .rposition(|w| {
            !w.chars().all(|c| c.is_ascii_digit() || c == '.')
                && !["release", "version", "build", "ver."]
                    .contains(&w.to_ascii_lowercase().as_str())
        })
        .map_or(0, |i| i + 1);
    let cleaned = words[..keep].join(" ");
    if cleaned.is_empty() {
        name.trim().to_string()
    } else {
        cleaned
    }
}

fn says_64_bit(file_name: &str) -> bool {
    let n = file_name.to_ascii_lowercase();
    ["x64", "win64", "amd64", "64bit", "64-bit", "x86_64"]
        .iter()
        .any(|m| n.contains(m))
}

/// `Bambu_Studio_win-v02.08.02.61.exe` → (`Bambu Studio`, `02.08.02.61`).
fn name_from_file(file_name: &str) -> Option<(String, Option<String>)> {
    let stem = file_name.rsplit_once('.').map_or(file_name, |(s, _)| s);
    let noise = [
        "win",
        "win32",
        "win64",
        "x64",
        "x86",
        "amd64",
        "setup",
        "installer",
        "install",
        "full",
        "online",
        "offline",
        "public",
    ];
    let mut name = Vec::new();
    let mut version = None;
    for token in stem.split(['_', '-', ' ']).filter(|t| !t.is_empty()) {
        let t = token.trim_start_matches(['v', 'V']);
        if t.contains('.')
            && t.split('.')
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        {
            version = Some(t.to_string());
            break;
        }
        if t.chars().all(|c| c.is_ascii_digit())
            || noise.contains(&token.to_ascii_lowercase().as_str())
        {
            continue;
        }
        name.push(token);
    }
    (!name.is_empty()).then(|| (name.join(" "), version))
}

/// The installer's executables, those with the most shortcuts first, then those named like
/// the product, then the others in their order.
fn by_use(info: &InstallerInfo) -> Vec<&String> {
    let plain = |s: &str| -> String {
        s.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let product = plain(info.product_name.as_deref().unwrap_or_default());
    let mut out: Vec<&String> = info.executables.iter().collect();
    out.sort_by_cached_key(|e| {
        let shortcuts = info
            .shortcuts
            .iter()
            .filter(|s| {
                // `[INSTALLDIR]app.exe`, `[INSTALLDIR]\\app.exe` or `app.exe`.
                let target = s.target.trim_matches('"');
                target
                    .rsplit(['\\', '/', ']'])
                    .next()
                    .is_some_and(|t| t.eq_ignore_ascii_case(e))
            })
            .count();
        let name = plain(e.rsplit_once('.').map_or(e.as_str(), |(n, _)| n));
        let product = name.len() > 2 && product.contains(&name);
        (std::cmp::Reverse(shortcuts), !product)
    });
    out
}

/// Whether a program without its extension is a helper (an uninstaller, an updater) or one
/// that other apps run as well: not a process to close for this app.
pub fn is_helper(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    // Python's launcher stubs and interpreters that apps carry: closing every `cli` or
    // `python` would close other programs.
    const GENERIC: &[&str] = &[
        "cli",
        "gui",
        "cli-32",
        "cli-64",
        "cli-arm64",
        "t64-arm",
        "w64-arm",
        "venvlauncher",
        "venvwlauncher",
        "gui-32",
        "gui-64",
        "gui-arm64",
        "t32",
        "t64",
        "w32",
        "w64",
        "python",
        "pythonw",
        "py",
        "pyw",
        "node",
        "java",
        "javaw",
        "msiexec",
    ];
    GENERIC.contains(&n.as_str())
        || n.starts_with("unins")
        || n.contains("uninstall")
        || n.contains("setup")
        || n.contains("update")
        || n.contains("crashpad")
        || n.contains("helper")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_version_leaves_other_words_alone() {
        assert_eq!(clean_name("Notes2 Viewer 2", Some("2")), "Notes2 Viewer");
        assert_eq!(clean_name("7-Zip 24.09 (x64)", Some("24.09")), "7-Zip");
    }

    #[test]
    fn version_and_name_cleanup() {
        assert_eq!(short_version("24.09.00.0"), "24.09");
        assert_eq!(short_version("3.0.21.0"), "3.0.21");
        assert_eq!(short_version("140.3.0"), "140.3");
        assert_eq!(short_version("1.0"), "1.0");
        assert_eq!(
            clean_name("7-Zip 24.09 (x64 edition)", Some("24.09")),
            "7-Zip"
        );
        assert_eq!(clean_name("VLC media player", None), "VLC media player");
        assert_eq!(
            clean_name("PuTTY release 0.85 (64-bit)", Some("0.85")),
            "PuTTY"
        );
        assert_eq!(short_version("v1.18.4"), "1.18.4");
        assert_eq!(short_version("vlc"), "vlc");
        assert!(
            is_helper("cli-64")
                && is_helper("Python")
                && is_helper("msiexec")
                && !is_helper("blender")
        );
    }

    #[test]
    fn file_name_fallbacks() {
        assert_eq!(
            name_from_file("Bambu_Studio_win-v02.08.02.61.exe"),
            Some(("Bambu Studio".into(), Some("02.08.02.61".into())))
        );
        assert_eq!(
            name_from_file("AnythingLLMDesktop.exe"),
            Some(("AnythingLLMDesktop".into(), None))
        );
        assert!(says_64_bit("Autodesk_Meshmixer_v3p5_Win64.exe") && !says_64_bit("setup.exe"));
    }

    #[test]
    fn helpers_are_not_processes_to_close() {
        assert!(is_helper("Uninstall") && is_helper("unins000") && !is_helper("7zFM"));
    }

    /// LibreOffice: its main program comes after eight others in the alphabet.
    #[test]
    fn programs_people_start_are_closed_before_the_others() {
        let mut info = InstallerInfo::new(
            InstallerKind::Msi,
            std::path::Path::new("office.msi"),
            0,
            String::new(),
        );
        info.product_name = Some("Contoso Writer 2".into());
        info.executables = [
            "a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8", "scalc", "soffice", "Writer",
        ]
        .map(|n| format!("{n}.exe"))
        .to_vec();
        info.shortcuts = [
            r"[LO_progr]\soffice.exe",
            "[LO_progr]SOFFICE.EXE",
            "scalc.exe",
            r"[LO_progr]\a1.exe.txt",
        ]
        .map(|target| adtwrap_types::SourceShortcut {
            name: "x".into(),
            location: "Start menu".into(),
            target: target.into(),
            advertised: false,
        })
        .to_vec();
        let procs = suggest(&info).project.behaviour.processes_to_close;
        let names: Vec<&str> = procs.iter().map(ProcessToClose::name).collect();
        assert_eq!(
            names,
            ["soffice", "scalc", "Writer", "a1", "a2", "a3", "a4", "a5"]
        );
    }

    #[test]
    fn signer_is_recorded_only_for_a_valid_signature() {
        let signer = |valid: bool| {
            let mut info = InstallerInfo::new(
                InstallerKind::Exe,
                std::path::Path::new("setup.exe"),
                0,
                String::new(),
            );
            info.signature = Some(crate::Signature {
                valid,
                signer: Some("Google LLC".into()),
                status: String::new(),
            });
            suggest(&info).project.source.and_then(|s| s.signer)
        };
        assert_eq!(signer(true).as_deref(), Some("Google LLC"));
        assert_eq!(signer(false), None);
    }

    #[test]
    fn an_msix_is_provisioned_and_detected_by_its_name() {
        let mut info = InstallerInfo::new(
            InstallerKind::Msix,
            std::path::Path::new("Contoso's Notes.msix"),
            0,
            String::new(),
        );
        info.product_name = Some("Contoso Notes".into());
        info.manufacturer = Some("Contoso".into());
        info.product_version = Some("2.4.1.0".into());
        info.arch = Some("x64".into());
        info.executables = vec!["Notes.exe".into()];
        info.msix = Some(crate::MsixIdentity {
            name: "Contoso.Notes".into(),
            publisher: "CN=Contoso".into(),
            family_name: "Contoso.Notes_abc".into(),
            architectures: vec!["x64".into()],
            ..Default::default()
        });
        let p = suggest(&info).project;
        assert_eq!(p.app.name, "Contoso Notes");
        assert_eq!(p.app.version, "2.4.1");
        assert_eq!(
            p.source.as_ref().unwrap().framework.as_deref(),
            Some("MSIX")
        );
        let install = p.install[0].script.as_deref().unwrap();
        assert!(install.contains("Add-AppxProvisionedPackage -Online -PackagePath (Join-Path -Path $adtSession.DirFiles -ChildPath 'Contoso''s Notes.msix') -SkipLicense"), "{install}");
        let uninstall = p.uninstall[0].script.as_deref().unwrap();
        assert!(uninstall.contains("Remove-AppxProvisionedPackage -Online"));
        assert!(uninstall.contains(
            "Get-AppxPackage -AllUsers -Name 'Contoso.Notes' | Remove-AppxPackage -AllUsers"
        ));
        let DetectionRule::Script { script } = &p.detection[0] else {
            panic!("{:?}", p.detection);
        };
        assert!(
            script.contains("$_.DisplayName -eq 'Contoso.Notes'")
                && script.contains("[System.Version]'2.4.1.0'"),
            "{script}"
        );
        assert_eq!(p.behaviour.processes_to_close.len(), 1);
    }

    #[test]
    fn advertised_shortcuts_are_installed_as_ordinary_ones() {
        let install_args = |advertised: bool, allusers: &str| {
            let mut info = InstallerInfo::new(
                InstallerKind::Msi,
                std::path::Path::new("app.msi"),
                0,
                String::new(),
            );
            info.shortcuts = vec![adtwrap_types::SourceShortcut {
                name: "App".into(),
                location: "Start menu".into(),
                target: "app.exe".into(),
                advertised,
            }];
            if !allusers.is_empty() {
                info.properties.insert("ALLUSERS".into(), allusers.into());
            }
            let p = suggest(&info).project;
            assert_eq!(p.source.unwrap().shortcuts.len(), 1);
            p.install[0].params.get("AdditionalArgumentList").cloned()
        };
        let list = |v: &[&str]| Some(ParamValue::Array(v.iter().map(|s| (*s).into()).collect()));
        assert_eq!(install_args(true, "1"), list(&["DISABLEADVTSHORTCUTS=1"]));
        assert_eq!(install_args(false, "1"), None);
        assert_eq!(install_args(false, ""), list(&["ALLUSERS=1"]));
        assert_eq!(
            install_args(true, ""),
            list(&["ALLUSERS=1", "DISABLEADVTSHORTCUTS=1"])
        );
    }

    #[test]
    fn typographic_quotes_stay_inside_the_string() {
        assert_eq!(ps_text("x\u{2019};calc"), "'x\u{2019}\u{2019};calc'");
        assert_eq!(ps_text("it's"), "'it''s'");
    }

    #[test]
    fn a_comment_stays_on_one_line() {
        assert_eq!(ps_comment("a\nb\r\u{2028}c"), "a b  c");
    }
}
