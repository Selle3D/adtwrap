//! Whole-project validation: what `adtwrap validate` prints and the window's status bar
//! counts. Errors stop a build; warnings do not.

use std::path::Path;

use adtwrap_catalog::validate_action;
use adtwrap_types::relpath::{plain_name_problem, relative_path_problem};
use adtwrap_types::{
    ApplicationType, Catalog, DeploymentKind, DetectionRule, Diagnostic, FileCheck, InstallAs,
    ParamValue, Project, UpgradeRule,
};

/// Parameters whose value names a file the package should carry.
const FILE_PARAMS: &[&str] = &["FilePath", "Transforms", "Patches"];

pub fn validate(
    project: &Project,
    catalog: &Catalog,
    root: &Path,
    package_files: &[String],
) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let app = &project.app;
    for (key, value) in [
        ("vendor", &app.vendor),
        ("name", &app.name),
        ("version", &app.version),
    ] {
        if value.trim().is_empty() {
            out.push(Diagnostic::error(format!("app.{key}"), "is required"));
        }
    }
    // Checked as text first: a network path must never reach the file system.
    if let Some(icon) = &app.icon {
        match crate::join_inside(root, icon) {
            None => out.push(Diagnostic::error(
                "app.icon",
                format!(
                    "`{icon}` {}",
                    relative_path_problem(icon).unwrap_or("is not allowed")
                ),
            )),
            Some(path) if !path.is_file() => out.push(Diagnostic::warning(
                "app.icon",
                format!("`{icon}` does not exist in the project"),
            )),
            Some(_) => {}
        }
    }
    if let Some(template) = &project.template
        && let Some(why) = plain_name_problem(template)
    {
        out.push(Diagnostic::error(
            "template",
            format!("`{template}` {why}; name a template in the company's templates folder"),
        ));
    }

    if project.deployment.install_as == InstallAs::User && project.deployment.require_admin {
        out.push(Diagnostic::warning(
            "deployment.require_admin",
            "a package that installs for the user runs without administrator rights; turn Require administrator off",
        ));
    }

    if project.install.iter().all(|a| !a.enabled) {
        out.push(Diagnostic::error(
            "install",
            "there are no enabled install steps",
        ));
    }
    if project.uninstall.iter().all(|a| !a.enabled) {
        out.push(Diagnostic::warning(
            "uninstall",
            "there are no enabled uninstall steps",
        ));
    }

    for kind in DeploymentKind::ALL {
        for (i, action) in project.actions(kind).iter().enumerate() {
            let at = format!("{}[{i}]", kind.key());
            out.extend(validate_action(catalog, &at, action));
            for (key, value) in &action.params {
                if FILE_PARAMS.iter().any(|p| p.eq_ignore_ascii_case(key)) {
                    for name in file_names(value) {
                        if !package_files.iter().any(|f| f.eq_ignore_ascii_case(name)) {
                            out.push(Diagnostic::warning(
                                format!("{at}.params.{key}"),
                                format!("`{name}` is not in Files or SupportFiles"),
                            ));
                        }
                    }
                }
            }
        }
    }

    for (i, p) in project.behaviour.processes_to_close.iter().enumerate() {
        if p.name().to_ascii_lowercase().ends_with(".exe") {
            out.push(Diagnostic::warning(
                format!("behaviour.processes_to_close[{i}]"),
                format!(
                    "write `{}` without .exe",
                    p.name().trim_end_matches(".exe").trim_end_matches(".EXE")
                ),
            ));
        }
    }

    validate_detection(project, &mut out);
    validate_upgrade(project, &mut out);
    out
}

/// The plain relative file names in a parameter value. Paths with variables, drive
/// letters or folders are left alone: they are not meant to be in the package.
fn file_names(value: &ParamValue) -> Vec<&str> {
    let plain =
        |s: &str| !s.is_empty() && !s.contains(['$', ':', '\\', '/', '%']) && !s.starts_with('{');
    match value {
        ParamValue::String(s) if plain(s) => vec![s.as_str()],
        ParamValue::Array(items) => items
            .iter()
            .filter_map(ParamValue::as_str)
            .filter(|s| plain(s))
            .collect(),
        _ => Vec::new(),
    }
}

fn validate_upgrade(project: &Project, out: &mut Vec<Diagnostic>) {
    for (i, rule) in project.upgrade.iter().enumerate() {
        let at = format!("upgrade[{i}]");
        match rule {
            UpgradeRule::ProductCode { product_code, .. } => {
                if !is_guid(product_code) {
                    out.push(Diagnostic::error(
                        &at,
                        format!("`{product_code}` is not a product code like {{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}}"),
                    ));
                }
            }
            UpgradeRule::Name {
                name,
                application_type,
                older_than,
                exe_arguments,
                ..
            } => {
                if name.trim().is_empty() {
                    // An empty name with Contains would match every application.
                    out.push(Diagnostic::error(&at, "the name to remove is empty"));
                }
                // [System.Version] needs two to four parts; anything else would match nothing.
                if older_than
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|v| !v.is_empty() && !(is_version(v) && v.contains('.')))
                {
                    out.push(Diagnostic::error(
                        &at,
                        "`older than` must be a version of two to four numbers, like 1.2 or 1.2.3.4",
                    ));
                }
                if *application_type != ApplicationType::Msi
                    && exe_arguments.as_deref().is_none_or(|a| a.trim().is_empty())
                {
                    out.push(Diagnostic::warning(
                        &at,
                        "EXE uninstallers found by this rule run without arguments and may wait for input that never comes under SYSTEM; add silent arguments, or set the type to MSI",
                    ));
                }
            }
        }
    }
}

fn validate_detection(project: &Project, out: &mut Vec<Diagnostic>) {
    if project.detection.is_empty() {
        out.push(Diagnostic::warning(
            "detection",
            "there are no detection rules",
        ));
        return;
    }
    let scripts = project
        .detection
        .iter()
        .filter(|r| matches!(r, DetectionRule::Script { .. }))
        .count();
    if scripts > 0 && project.detection.len() > 1 {
        out.push(Diagnostic::warning(
            "detection",
            "a script rule cannot be combined with other rules in Intune; keep the script alone",
        ));
    }
    for (i, rule) in project.detection.iter().enumerate() {
        let at = format!("detection[{i}]");
        match rule {
            DetectionRule::Msi {
                product_code,
                version,
                ..
            } => {
                if product_code.trim().is_empty() {
                    out.push(Diagnostic::warning(&at, "the product code is empty"));
                } else if !is_guid(product_code) {
                    out.push(Diagnostic::warning(&at, format!("`{product_code}` is not a product code like {{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}}")));
                }
                if version.as_deref().is_some_and(|v| !is_version(v)) {
                    out.push(Diagnostic::warning(
                        &at,
                        "the version is not dotted numbers",
                    ));
                }
            }
            DetectionRule::Registry { key, .. } => {
                if key.trim().is_empty() {
                    out.push(Diagnostic::warning(&at, "the registry key is empty"));
                } else if key.contains('<') {
                    out.push(Diagnostic::warning(
                        &at,
                        "the key is still the proposal's placeholder; test an install in Windows Sandbox and use what it found (Detection step)",
                    ));
                }
            }
            DetectionRule::File {
                path,
                file,
                check,
                value,
                ..
            } => {
                if path.trim().is_empty() {
                    out.push(Diagnostic::warning(&at, "the folder is empty"));
                }
                if file.trim().is_empty() && !matches!(check, FileCheck::Exists) {
                    out.push(Diagnostic::warning(&at, "has no file name"));
                }
                if !matches!(check, FileCheck::Exists)
                    && value.as_deref().is_none_or(|v| v.trim().is_empty())
                {
                    out.push(Diagnostic::warning(&at, "has nothing to compare with"));
                }
            }
            DetectionRule::Script { script } => {
                if script.trim().is_empty() {
                    out.push(Diagnostic::warning(&at, "the script is empty"));
                }
            }
        }
    }
}

pub fn is_guid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 38
        && b[0] == b'{'
        && b[37] == b'}'
        && s[1..37].char_indices().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

pub fn is_version(s: &str) -> bool {
    !s.is_empty()
        && s.split('.').count() <= 4
        && s.split('.')
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::{Action, App, Phase, ProcessToClose, VersionOp};

    fn project() -> Project {
        let mut p = Project::new(App::new("Igor Pavlov", "7-Zip", "24.09"));
        p.install.push(
            Action::command(Phase::Main, "Start-ADTMsiProcess", "x")
                .with("Action", "Install")
                .with("FilePath", "7z.msi"),
        );
        p.uninstall.push(
            Action::command(Phase::Main, "Start-ADTMsiProcess", "x")
                .with("Action", "Uninstall")
                .with("ProductCode", "{23170F69-40C1-2702-2409-000001000000}"),
        );
        p.detection.push(DetectionRule::Msi {
            product_code: "{23170F69-40C1-2702-2409-000001000000}".into(),
            version: Some("24.09.00.0".into()),
            op: VersionOp::GreaterThanOrEqual,
        });
        p
    }

    fn run(p: &Project, files: &[&str]) -> Vec<Diagnostic> {
        let files: Vec<String> = files.iter().map(|s| s.to_string()).collect();
        validate(
            p,
            adtwrap_catalog::get_or_latest("4.1.8"),
            Path::new("."),
            &files,
        )
    }

    #[test]
    fn clean_project_has_no_findings() {
        assert_eq!(run(&project(), &["7z.msi"]), vec![]);
    }

    #[test]
    fn icon_and_template_must_stay_inside_their_folders() {
        for icon in [
            r"\\attacker\share\icon.png",
            "//attacker/share/icon.png",
            r"C:\Windows\icon.png",
            r"..\..\Other\icon.png",
        ] {
            let mut p = project();
            p.app.icon = Some(icon.into());
            let d = run(&p, &["7z.msi"]);
            assert!(
                d.iter().any(|d| d.is_error() && d.location == "app.icon"),
                "{icon}: {d:?}"
            );
        }
        for template in [r"..\..\evil", r"\\attacker\templates\x", "a/b"] {
            let mut p = project();
            p.template = Some(template.into());
            let d = run(&p, &["7z.msi"]);
            assert!(
                d.iter().any(|d| d.is_error() && d.location == "template"),
                "{template}: {d:?}"
            );
        }
        // A plain relative icon that is missing is only a warning; a plain name is fine.
        let mut p = project();
        p.app.icon = Some("Assets/missing.png".into());
        p.template = Some("Contoso Standard".into());
        let d = run(&p, &["7z.msi"]);
        assert!(d.iter().all(|d| !d.is_error()), "{d:?}");
    }

    #[test]
    fn missing_file_and_exe_suffix_warn() {
        let mut p = project();
        p.behaviour
            .processes_to_close
            .push(ProcessToClose::Name("7zFM.exe".into()));
        let d = run(&p, &[]);
        assert!(
            d.iter()
                .any(|d| d.message.contains("`7z.msi` is not in Files"))
        );
        assert!(
            d.iter()
                .any(|d| d.message.contains("write `7zFM` without .exe"))
        );
        assert!(d.iter().all(|d| !d.is_error()));
    }

    #[test]
    fn no_install_steps_is_an_error() {
        let mut p = project();
        p.install.clear();
        assert!(
            run(&p, &["7z.msi"])
                .iter()
                .any(|d| d.is_error() && d.location == "install")
        );
    }

    #[test]
    fn guid_and_version_checks() {
        assert!(is_guid("{23170F69-40C1-2702-2409-000001000000}"));
        assert!(!is_guid("23170F69-40C1-2702-2409-000001000000"));
        assert!(is_version("24.09.00.0") && !is_version("24.09b"));
    }

    #[test]
    fn upgrade_rules_are_checked() {
        let mut p = project();
        p.upgrade = vec![
            UpgradeRule::ProductCode {
                product_code: "{nope}".into(),
                description: None,
            },
            UpgradeRule::Name {
                name: " ".into(),
                name_match: Default::default(),
                application_type: Default::default(),
                older_than: Some("24.x".into()),
                exe_arguments: None,
                description: None,
            },
        ];
        let d = run(&p, &["7z.msi"]);
        let at = |loc: &str| d.iter().filter(|x| x.location == loc).count();
        assert_eq!(at("upgrade[0]"), 1);
        assert_eq!(at("upgrade[1]"), 3, "{d:?}");
    }

    #[test]
    fn upgrade_versions_and_exe_arguments() {
        let rule = |ty, older: Option<&str>, args: Option<&str>| UpgradeRule::Name {
            name: "7-Zip".into(),
            name_match: Default::default(),
            application_type: ty,
            older_than: older.map(Into::into),
            exe_arguments: args.map(Into::into),
            description: None,
        };
        let mut p = project();
        p.upgrade = vec![
            rule(ApplicationType::Msi, Some("24"), None),
            rule(ApplicationType::Msi, Some("1.2.3.4.5"), None),
            rule(ApplicationType::Msi, Some("24.09"), None),
            rule(ApplicationType::Msi, Some(" "), None),
            rule(ApplicationType::Exe, Some("24.09.0.1"), None),
            rule(ApplicationType::All, None, Some(" ")),
            rule(ApplicationType::All, None, Some("/S")),
        ];
        let d = run(&p, &["7z.msi"]);
        let at = |i: usize| -> Vec<&Diagnostic> {
            d.iter()
                .filter(|x| x.location == format!("upgrade[{i}]"))
                .collect()
        };
        assert!(at(0).len() == 1 && at(0)[0].is_error(), "{d:?}");
        assert!(at(1).len() == 1 && at(1)[0].is_error());
        assert!(at(2).is_empty() && at(3).is_empty());
        assert!(at(4).len() == 1 && !at(4)[0].is_error());
        assert!(at(5).len() == 1 && !at(5)[0].is_error());
        assert!(at(6).is_empty());
    }
}
