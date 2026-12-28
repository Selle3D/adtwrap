//! Whole-project validation: what `adtwrap validate` prints and the window's status bar
//! counts. Errors stop a build; warnings do not.

use std::path::Path;

use adtwrap_catalog::validate_action;
use adtwrap_types::relpath::{plain_name_problem, relative_path_problem};
use adtwrap_types::{
    ApplicationType, Catalog, DeploymentKind, DetectionRule, Diagnostic, FileCheck, InstallAs,
    ParamValue, PerUser, Project, RegistryCheck, UpgradeRule,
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

    // An installer that only installs per user may be all the package runs.
    let per_user_installer = project.per_user.is_active() && project.per_user.installer.is_some();
    if project.install.iter().all(|a| !a.enabled) && !per_user_installer {
        out.push(Diagnostic::error(
            "install",
            "there are no enabled install steps",
        ));
    }
    if project.uninstall.iter().all(|a| !a.enabled)
        && !(per_user_installer && project.per_user.cleanup_on_uninstall)
    {
        out.push(Diagnostic::warning(
            "uninstall",
            "there are no enabled uninstall steps",
        ));
    }

    for kind in DeploymentKind::ALL {
        for (i, action) in project.actions(kind).iter().enumerate() {
            let at = format!("{}[{i}]", kind.key());
            out.extend(validate_action(catalog, &at, action));
            // Uninstall-ADTApplication -Name matches by Contains unless told otherwise.
            if action.enabled
                && action
                    .command
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case("Uninstall-ADTApplication"))
                && let Some(ParamValue::String(name)) = action.params.get("Name")
            {
                let how = match action.params.get("NameMatch").and_then(|v| v.as_str()) {
                    Some(m) if m.eq_ignore_ascii_case("Exact") => adtwrap_types::NameMatch::Exact,
                    Some(m) if m.eq_ignore_ascii_case("Wildcard") => {
                        adtwrap_types::NameMatch::Wildcard
                    }
                    Some(m) if m.eq_ignore_ascii_case("Regex") => adtwrap_types::NameMatch::Regex,
                    _ => adtwrap_types::NameMatch::Contains,
                };
                if let Some(why) = broad_name(name, how, &project.app.vendor) {
                    out.push(Diagnostic::warning(
                        format!("{at}.params.Name"),
                        format!(
                            "{why}, so the step may remove other applications too; set NameMatch to Exact with the name Add/Remove Programs shows"
                        ),
                    ));
                }
            }
            let msi = action.command.as_deref().is_some_and(|c| {
                [
                    "Start-ADTMsiProcess",
                    "Start-ADTMsiProcessAsUser",
                    "Start-ADTMspProcess",
                ]
                .iter()
                .any(|m| m.eq_ignore_ascii_case(c))
            });
            if action.enabled
                && action.hides_arguments()
                && msi
                && let Some(key) = action.secret_looking_param()
            {
                out.push(Diagnostic::warning(
                    format!("{at}.params.{key}"),
                    format!(
                        "{key} is kept out of the toolkit log, but Windows Installer's own log \
                         of the MSI still shows it in plain text"
                    ),
                ));
            }
            if action.enabled
                && !action.hides_arguments()
                && let Some(key) = action.secret_looking_param()
            {
                out.push(Diagnostic::warning(
                    format!("{at}.params.{key}"),
                    if action.can_hide_arguments() {
                        format!(
                            "{key} looks like it holds a licence key or password; turn on \
                             \"Hide the arguments\" to keep it out of the log and the documents"
                        )
                    } else {
                        format!(
                            "{key} looks like it holds a licence key or password, and this \
                             command cannot keep it out of the log"
                        )
                    },
                ));
            }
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

    validate_behaviour(project, &mut out);
    validate_detection(project, &mut out);
    validate_upgrade(project, &mut out);
    validate_per_user(project, package_files, &mut out);
    validate_intune(project, &mut out);
    validate_return_codes(project, &mut out);
    validate_shortcuts(project, &mut out);
    validate_allusers(project, &mut out);
    validate_configmgr(project, &mut out);
    validate_requirements(project, &mut out);
    validate_prerequisites(project, package_files, &mut out);
    out
}

/// Installers that download what they install while they run: a package must carry the
/// offline one. By file name, lowercase, with what to use instead.
const WEB_INSTALLERS: &[(&str, &str)] = &[
    (
        "microsoftedgewebview2setup.exe",
        "is the WebView2 bootstrapper, which downloads the runtime while it installs; use the Evergreen Standalone Installer (MicrosoftEdgeWebView2RuntimeInstallerX64.exe and the like)",
    ),
    (
        "microsoftedgesetup.exe",
        "is Edge's online installer; use the offline installer for your channel",
    ),
];

/// Parts of a file name that say the installer downloads the rest.
const WEB_INSTALLER_WORDS: &[&str] = &[
    "webinstall",
    "web-install",
    "web_install",
    "websetup",
    "web-setup",
    "web_setup",
    "netinstall",
    "onlineinstall",
    "online-install",
    "online_install",
    "bootstrapper",
];

/// Why `name` (a file name) looks like an installer that downloads what it installs.
/// Known ones are errors; the rest are a warning.
fn web_installer(name: &str) -> Option<(bool, String)> {
    let lower = name.to_ascii_lowercase();
    if let Some((_, why)) = WEB_INSTALLERS.iter().find(|(n, _)| *n == lower) {
        return Some((true, (*why).to_string()));
    }
    // ndp48-web.exe, NDP481-Web.exe: .NET Framework's web installers.
    if lower.starts_with("ndp") && lower.ends_with("-web.exe") {
        return Some((
            true,
            "is the .NET Framework web installer, which downloads the framework while it installs; use the offline installer".into(),
        ));
    }
    if lower.starts_with("javasetup") && lower.ends_with(".exe") {
        return Some((
            true,
            "is Java's online installer; use the offline installer".into(),
        ));
    }
    WEB_INSTALLER_WORDS
        .iter()
        .find(|w| lower.contains(*w))
        .map(|w| {
            (
                false,
                format!(
                    "has `{w}` in its name, which usually means it downloads what it installs; the package must carry an offline installer"
                ),
            )
        })
}

/// Each prerequisite needs an offline installer in the package and rules that find it, so
/// it is installed once and not again at every installation.
fn validate_prerequisites(project: &Project, package_files: &[String], out: &mut Vec<Diagnostic>) {
    if project.prerequisites.is_empty() {
        return;
    }
    if !project.deployment.install_as.is_system() {
        out.push(Diagnostic::warning(
            "prerequisites",
            "a package that installs for the user runs without administrator rights, which most prerequisites need; deliver them as dependencies in Intune or Configuration Manager instead",
        ));
    }
    let mut files: Vec<String> = Vec::new();
    for (i, p) in project.prerequisites.iter().enumerate() {
        let at = format!("prerequisites[{i}]");
        if p.name.trim().is_empty() {
            out.push(Diagnostic::warning(
                format!("{at}.name"),
                "has no name; the log and the documents name it by its file",
            ));
        }
        let file = p.file.trim();
        if file.is_empty() {
            out.push(Diagnostic::error(
                format!("{at}.file"),
                "names no installer; add one in Files, such as Prereqs\\VC_redist.x64.exe",
            ));
        } else if let Some(why) = relative_path_problem(file) {
            out.push(Diagnostic::error(
                format!("{at}.file"),
                format!("`{file}` {why}"),
            ));
        } else {
            let lower = file.to_ascii_lowercase();
            if !lower.ends_with(".exe") && !lower.ends_with(".msi") {
                out.push(Diagnostic::error(
                    format!("{at}.file"),
                    format!("`{file}` is not an EXE or an MSI"),
                ));
            }
            let normal = file.replace('/', "\\");
            if !package_files
                .iter()
                .any(|f| f.eq_ignore_ascii_case(&normal))
            {
                out.push(Diagnostic::error(
                    format!("{at}.file"),
                    format!("`{file}` is not in Files"),
                ));
            }
            if let Some((known, why)) = web_installer(p.file_name()) {
                let d = if known {
                    Diagnostic::error
                } else {
                    Diagnostic::warning
                };
                out.push(d(format!("{at}.file"), format!("{} {why}", p.file_name())));
            }
            if files.iter().any(|f| f.eq_ignore_ascii_case(&normal)) {
                out.push(Diagnostic::warning(
                    format!("{at}.file"),
                    format!("another prerequisite installs `{file}` as well"),
                ));
            }
            files.push(normal);
        }
        if !p.is_msi() && p.arguments().is_none() && !file.is_empty() {
            out.push(Diagnostic::warning(
                format!("{at}.arguments"),
                "has no arguments; most EXE installers need some to install without a window (Visual C++: /install /quiet /norestart)",
            ));
        }
        if let Some(v) = p.variant_name()
            && project.variant(v).is_none()
        {
            out.push(Diagnostic::error(
                format!("{at}.variant"),
                format!("there is no variant named `{v}`"),
            ));
        }
        if p.detection.is_empty() {
            out.push(Diagnostic::error(
                format!("{at}.detection"),
                "has no detection rule, so it would be installed again at every installation; add a rule that finds it once it is installed",
            ));
        }
        for (j, rule) in p.detection.iter().enumerate() {
            let rat = format!("{at}.detection[{j}]");
            // The deployment runs as SYSTEM: HKCU and the profile are SYSTEM's then.
            if project.deployment.install_as.is_system()
                && let Some(where_) = per_user_place(rule)
            {
                out.push(Diagnostic::warning(
                    &rat,
                    format!(
                        "looks in {where_}, but the package runs as SYSTEM, whose own that is; look in HKLM or a machine folder"
                    ),
                ));
            }
            validate_rule(rule, &rat, None, out);
        }
    }
}

/// A deadline PowerShell can read in any culture: `yyyy-MM-dd`, optionally `THH:mm` or
/// `THH:mm:ss`.
fn is_iso_deadline(s: &str) -> bool {
    let (date, time) = s.split_once('T').unwrap_or((s, ""));
    let digits = |p: &str, n: usize| p.len() == n && p.bytes().all(|b| b.is_ascii_digit());
    let d: Vec<&str> = date.split('-').collect();
    let date_ok = d.len() == 3
        && digits(d[0], 4)
        && digits(d[1], 2)
        && digits(d[2], 2)
        && (1..=12).contains(&d[1].parse::<u32>().unwrap_or(0))
        && (1..=31).contains(&d[2].parse::<u32>().unwrap_or(0));
    let t: Vec<&str> = time.split(':').collect();
    let time_ok = time.is_empty()
        || ((t.len() == 2 || t.len() == 3)
            && t.iter().all(|p| digits(p, 2))
            && t[0].parse::<u32>().unwrap_or(99) < 24
            && t[1..].iter().all(|p| p.parse::<u32>().unwrap_or(99) < 60));
    date_ok && time_ok
}

/// Welcome dialog settings PSADT would refuse or ignore.
fn validate_behaviour(project: &Project, out: &mut Vec<Diagnostic>) {
    let b = &project.behaviour;
    if !project.deployment.install_as.is_system()
        && b.processes_to_close.is_empty()
        && project
            .uninstall
            .iter()
            .any(|a| a.enabled && a.command.is_some())
    {
        out.push(Diagnostic::warning(
            "behaviour.processes_to_close",
            "a setup installed for the user often starts the app when it is done, and its uninstaller then waits for the app or fails; name the app's process here so it is closed first",
        ));
    }
    if let Some(d) = b.defer_deadline.as_deref().map(str::trim)
        && !d.is_empty()
        && !is_iso_deadline(d)
    {
        out.push(Diagnostic::error(
            "behaviour.defer_deadline",
            format!("write the deadline `{d}` as yyyy-MM-dd or yyyy-MM-ddTHH:mm"),
        ));
    }
    if !b.show_welcome {
        return;
    }
    let procs = !b.processes_to_close.is_empty();
    if b.defer_only_when_running && b.allow_defer && !procs {
        out.push(Diagnostic::warning(
            "behaviour.defer_only_when_running",
            "there are no processes to close, so deferral is always offered",
        ));
    }
    if b.countdown == Some(adtwrap_types::WelcomeCountdown::Continue) && !b.allow_defer {
        out.push(Diagnostic::warning(
            "behaviour.countdown",
            "going on with the install has no effect without deferral; the countdown closes the apps",
        ));
    }
    if b.countdown == Some(adtwrap_types::WelcomeCountdown::CloseAppsAlways) && !procs {
        out.push(Diagnostic::warning(
            "behaviour.countdown",
            "there are no processes to close, so there is no countdown",
        ));
    }
    if b.prompt_to_save && !procs {
        out.push(Diagnostic::warning(
            "behaviour.prompt_to_save",
            "there are no processes to close, so there is nothing to save",
        ));
    }
    if b.required_disk_mb.is_some() && !b.check_disk_space {
        out.push(Diagnostic::warning(
            "behaviour.required_disk_mb",
            "the required disk space is only used when the disk space check is on",
        ));
    }
}

/// What the Configuration Manager console would refuse or what makes no sense.
fn validate_configmgr(project: &Project, out: &mut Vec<Diagnostic>) {
    let cm = &project.configmgr;
    let max = cm.max_run_minutes.unwrap_or(60);
    if !(15..=720).contains(&max) {
        out.push(Diagnostic::warning(
            "configmgr.max_run_minutes",
            "Configuration Manager takes a maximum run time from 15 to 720 minutes",
        ));
    }
    if cm.estimated_run_minutes.unwrap_or(15) > max {
        out.push(Diagnostic::warning(
            "configmgr.estimated_run_minutes",
            format!("the estimated run time is longer than the maximum run time of {max} minutes"),
        ));
    }
    let lists = cm
        .dependencies
        .iter()
        .map(|d| ("dependencies", &d.application))
        .enumerate()
        .chain(
            cm.supersedes
                .iter()
                .map(|s| ("supersedes", &s.application))
                .enumerate(),
        );
    for (i, (list, name)) in lists {
        if name.trim().is_empty() {
            out.push(Diagnostic::warning(
                format!("configmgr.{list}[{i}]"),
                format!(
                    "the {} row has no application name and is left out",
                    if list == "dependencies" {
                        "dependency"
                    } else {
                        "supersedence"
                    }
                ),
            ));
        }
    }
    let mut seen = std::collections::HashSet::new();
    for (i, d) in cm.deployments.iter().enumerate() {
        let at = format!("configmgr.deployments[{i}]");
        let name = d.collection.trim();
        if name.is_empty() {
            out.push(Diagnostic::warning(
                at,
                "the deployment names no collection and is left out",
            ));
            continue;
        }
        if !seen.insert(name.to_lowercase()) {
            out.push(Diagnostic::error(
                at.clone(),
                format!("{name} has a deployment above already; a collection gets one deployment of an application"),
            ));
        }
        if let Some(new) = &d.create {
            for (g, group) in new.ad_groups.iter().enumerate() {
                let group = group.trim();
                let at = format!("configmgr.deployments[{i}].create.ad_groups[{g}]");
                let parts: Vec<&str> = group.split('\\').collect();
                if group.is_empty() {
                    out.push(Diagnostic::warning(
                        at,
                        "the AD group row is empty and is left out",
                    ));
                } else if parts.len() != 2
                    || parts.iter().any(|p| p.trim().is_empty())
                    || group.chars().any(|c| c == '"' || c.is_control())
                {
                    out.push(Diagnostic::error(
                        at,
                        format!("{group} is not an AD group as Configuration Manager names it: DOMAIN\\Group"),
                    ));
                }
            }
            if let Some(folder) = new.folder.as_deref() {
                let bad = folder.split(['\\', '/']).map(str::trim).find(|p| {
                    *p == "."
                        || *p == ".."
                        || p.chars().any(|c| {
                            c.is_control() || matches!(c, '*' | '?' | '"' | '<' | '>' | '|' | ':')
                        })
                });
                if let Some(part) = bad {
                    out.push(Diagnostic::error(
                        format!("configmgr.deployments[{i}].create.folder"),
                        format!("the folder name {part} is one Configuration Manager refuses"),
                    ));
                }
            }
        }
        if d.purpose == adtwrap_types::CmPurpose::Available
            && (d.deadline_days.is_some()
                || d.override_service_window
                || d.reboot_outside_service_window)
        {
            out.push(Diagnostic::warning(
                at,
                "a deadline and the maintenance window settings are only for a required deployment",
            ));
        }
    }
}

/// The MSI property assignments (`NAME=value`) in an MSI step's argument lists, with the
/// value's quotes removed. Names are upper-cased.
pub fn msi_assignments(action: &adtwrap_types::Action) -> Vec<(String, String)> {
    fn texts(v: &ParamValue, out: &mut Vec<String>) {
        match v {
            ParamValue::String(s) => out.push(s.clone()),
            ParamValue::Array(items) => items.iter().for_each(|i| texts(i, out)),
            _ => {}
        }
    }
    let mut lines = Vec::new();
    for (name, value) in &action.params {
        if name.eq_ignore_ascii_case("AdditionalArgumentList")
            || name.eq_ignore_ascii_case("ArgumentList")
        {
            texts(value, &mut lines);
        }
    }
    let mut out = Vec::new();
    for line in lines {
        let mut rest = line.trim();
        while !rest.is_empty() {
            let Some(eq) = rest.find('=') else { break };
            let name = rest[..eq].trim();
            let after = &rest[eq + 1..];
            let (value, next) = if let Some(q) = after.strip_prefix('"') {
                let end = q.find('"').unwrap_or(q.len());
                (&q[..end], q.get(end + 1..).unwrap_or(""))
            } else {
                let end = after.find(char::is_whitespace).unwrap_or(after.len());
                (&after[..end], &after[end..])
            };
            // A name is the last word before `=`: switches like /qn are skipped.
            let name = name.rsplit(char::is_whitespace).next().unwrap_or(name);
            if !name.is_empty() && !name.starts_with(['/', '-']) {
                out.push((name.to_ascii_uppercase(), value.to_string()));
            }
            rest = next.trim_start();
        }
    }
    out
}

/// An MSI installed without ALLUSERS=1 or 2 installs for the user who runs it, which in the
/// system context is SYSTEM.
fn validate_allusers(project: &Project, out: &mut Vec<Diagnostic>) {
    let source = project.source.as_ref();
    let source_file = source.map(|s| s.file.to_ascii_lowercase());
    for (i, a) in project.install.iter().enumerate() {
        let is_msi_install = a
            .command
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("Start-ADTMsiProcess"))
            && a.params
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case("Action"))
                .and_then(|(_, v)| v.as_str())
                .is_none_or(|v| v.eq_ignore_ascii_case("Install"));
        if !a.enabled || !is_msi_install {
            continue;
        }
        let set = msi_assignments(a);
        let get = |k: &str| {
            set.iter()
                .rev()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.as_str())
        };
        let at = format!("install[{i}]");
        let per_user = get("MSIINSTALLPERUSER") == Some("1");
        match get("ALLUSERS") {
            Some("1") => {}
            Some("2") if !per_user => {}
            Some(v) => out.push(Diagnostic::warning(
                &at,
                format!(
                    "ALLUSERS={}{} installs the MSI for the user who runs it; in the system \
                     context that is SYSTEM. ALLUSERS=1 installs it for all users.",
                    if v.is_empty() { "\"\"" } else { v },
                    if per_user {
                        " with MSIINSTALLPERUSER=1"
                    } else {
                        ""
                    }
                ),
            )),
            None => {
                // Only the source MSI is known: its own Property table says what it does.
                let runs_source = a
                    .params
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case("FilePath"))
                    .and_then(|(_, v)| v.as_str())
                    .map(|f| {
                        f.rsplit(['\\', '/'])
                            .next()
                            .unwrap_or(f)
                            .to_ascii_lowercase()
                    })
                    .is_some_and(|f| Some(&f) == source_file.as_ref());
                let props = source.map(|s| &s.properties);
                if let Some(props) = props.filter(|p| runs_source && !p.is_empty())
                    && !matches!(props.get("ALLUSERS").map(String::as_str), Some("1" | "2"))
                {
                    out.push(Diagnostic::warning(
                        &at,
                        "the MSI does not set ALLUSERS, so it installs for the user who runs \
                         it: in the system context that is SYSTEM. Add ALLUSERS=1 to the \
                         AdditionalArgumentList.",
                    ));
                }
            }
        }
    }
}

/// Advertised shortcuts start a Windows Installer repair when a component is missing; an
/// install that does not turn them into ordinary shortcuts gets a warning.
fn validate_shortcuts(project: &Project, out: &mut Vec<Diagnostic>) {
    let Some(source) = &project.source else {
        return;
    };
    let advertised: Vec<&str> = source
        .advertised_shortcuts()
        .map(|s| s.name.as_str())
        .collect();
    if advertised.is_empty() {
        return;
    }
    fn mentions(value: &ParamValue) -> bool {
        match value {
            ParamValue::String(s) => contains_ci(s, "DISABLEADVTSHORTCUTS"),
            ParamValue::Array(items) => items.iter().any(mentions),
            _ => false,
        }
    }
    let handled = project.install.iter().any(|a| {
        a.params.values().any(mentions)
            || a.script
                .as_deref()
                .is_some_and(|s| contains_ci(s, "DISABLEADVTSHORTCUTS"))
    });
    if !handled {
        out.push(Diagnostic::warning(
            "source.shortcuts",
            format!(
                "the MSI creates advertised shortcuts ({}), which can start a repair as the \
                 user; add DISABLEADVTSHORTCUTS=1 to the install's AdditionalArgumentList",
                advertised.join(", ")
            ),
        ));
    }
}

/// A code means one thing, and a hard restart is a restart.
fn validate_return_codes(project: &Project, out: &mut Vec<Diagnostic>) {
    let d = &project.deployment;
    for code in &d.hard_reboot_exit_codes {
        if !d.reboot_exit_codes.contains(code) {
            out.push(Diagnostic::error(
                "deployment.hard_reboot_exit_codes",
                format!("{code} is not a restart code; add it to the restart codes too"),
            ));
        }
    }
    if !d.success_exit_codes.is_empty() && !d.success_exit_codes.contains(&0) {
        out.push(Diagnostic::warning(
            "deployment.success_exit_codes",
            "0 is not a success code here, so an installer that ends normally is a failure; add 0",
        ));
    }
    let lists: [(&str, &[i64]); 4] = [
        ("deployment.success_exit_codes", &d.success_exit_codes),
        ("deployment.reboot_exit_codes", &d.reboot_exit_codes),
        ("deployment.retry_exit_codes", &d.retry_exit_codes),
        ("deployment.failure_exit_codes", &d.failure_exit_codes),
    ];
    for (i, (at, codes)) in lists.iter().enumerate() {
        for code in codes.iter() {
            if let Some((other, _)) = lists[..i].iter().find(|(_, c)| c.contains(code)) {
                out.push(Diagnostic::error(
                    *at,
                    format!(
                        "{code} is also in {}; a code means one thing",
                        other.trim_start_matches("deployment.").replace('_', " ")
                    ),
                ));
            }
        }
    }
}

/// The shared requirements and dependencies.
fn validate_requirements(project: &Project, out: &mut Vec<Diagnostic>) {
    if project.requirements.min_processors == Some(0) {
        out.push(Diagnostic::warning(
            "requirements.min_processors",
            "0 asks for nothing; leave it empty",
        ));
    }
    for (i, d) in project.dependencies.iter().enumerate() {
        let at = format!("dependencies[{i}]");
        match (d.package(), d.intune_app_id(), d.configmgr_application()) {
            (None, None, None) => out.push(Diagnostic::error(
                &at,
                "names no package, Intune app or Configuration Manager application",
            )),
            (None, Some(_), None) => out.push(Diagnostic::warning(
                &at,
                "names only an Intune app, so Configuration Manager does not get it",
            )),
            (None, None, Some(_)) => out.push(Diagnostic::warning(
                &at,
                "names only a Configuration Manager application, so Intune does not get it",
            )),
            (Some(p), _, _)
                if !(2..=3).contains(
                    &p.split(['\\', '/'])
                        .filter(|s| !s.trim().is_empty())
                        .count(),
                ) =>
            {
                out.push(Diagnostic::error(
                    format!("{at}.package"),
                    format!("`{p}` is not Vendor\\App or Vendor\\App\\Version"),
                ))
            }
            _ => {}
        }
        // Intune's app ids are bare GUIDs; one in braces is taken too.
        if let Some(id) = d.intune_app_id()
            && !is_guid(&id)
            && !is_guid(&format!("{{{id}}}"))
        {
            out.push(Diagnostic::error(
                format!("{at}.intune_app_id"),
                format!("`{id}` is not an Intune app id"),
            ));
        }
    }
    if project.has_tool_requirements() {
        out.push(Diagnostic::warning(
            "requirements",
            "requirements or dependencies are still kept under Intune or Configuration Manager; move them to the shared ones so both tools get them",
        ));
    }
}

/// The Intune delivery settings: what Intune would refuse, or what cannot be meant.
fn validate_intune(project: &Project, out: &mut Vec<Diagnostic>) {
    let d = &project.intune;
    if let Some(m) = d.max_run_minutes
        && !(1..=1440).contains(&m)
    {
        out.push(Diagnostic::error(
            "intune.max_run_minutes",
            "must be from 1 to 1440 minutes",
        ));
    }
    if d.min_processors == Some(0) {
        out.push(Diagnostic::warning(
            "intune.min_processors",
            "0 asks for nothing; leave it empty",
        ));
    }
    for (i, r) in d.requirement_scripts.iter().enumerate() {
        if r.name.trim().is_empty() {
            out.push(Diagnostic::error(
                format!("intune.requirement_scripts[{i}].name"),
                "is required: the admin center lists requirements by it",
            ));
        }
        if r.script.trim().is_empty() {
            out.push(Diagnostic::error(
                format!("intune.requirement_scripts[{i}].script"),
                "is empty",
            ));
        }
    }
    for (i, dep) in d.dependencies.iter().enumerate() {
        let package = dep
            .package
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let id = dep
            .app_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let at = format!("intune.dependencies[{i}]");
        match (package, id) {
            (None, None) => out.push(Diagnostic::error(at, "names no package and no app id")),
            (Some(_), Some(_)) => out.push(Diagnostic::warning(
                at,
                "has both a package and an app id; the app id is used",
            )),
            (Some(p), None)
                if !(2..=3).contains(
                    &p.split(['\\', '/'])
                        .filter(|s| !s.trim().is_empty())
                        .count(),
                ) =>
            {
                out.push(Diagnostic::error(
                    at,
                    "write the package as Vendor\\App or Vendor\\App\\Version",
                ));
            }
            _ => {}
        }
    }
    if d.native_detection == Some(true) && project.has_variant_detection() {
        out.push(Diagnostic::warning(
            "intune.native_detection",
            "a variant has detection rules of its own, which only the detection script applies, so the script is sent instead",
        ));
    } else if d.native_detection == Some(true)
        && project
            .detection
            .iter()
            .any(|r| matches!(r, adtwrap_types::DetectionRule::Script { .. }))
    {
        out.push(Diagnostic::warning(
            "intune.native_detection",
            "a script rule has no Intune rule of its own, so the detection script is sent instead",
        ));
    }
}

/// Commands that already write into every user's profile.
const ALL_USERS_COMMANDS: &[&str] = &[
    "Invoke-ADTAllUsersRegistryAction",
    "Copy-ADTFileToUserProfiles",
];

fn validate_per_user(project: &Project, package_files: &[String], out: &mut Vec<Diagnostic>) {
    let pu = &project.per_user;
    if !pu.is_active() {
        return;
    }
    let has = |name: &str| package_files.iter().any(|f| f.eq_ignore_ascii_case(name));
    if project.deployment.install_as == InstallAs::User {
        out.push(Diagnostic::error(
            "per_user",
            "Active Setup is written to HKLM, which a package running as the user cannot do; set Install for to the machine or every user, or make these settings ordinary install steps",
        ));
    } else if !project.deployment.require_admin {
        out.push(Diagnostic::warning(
            "deployment.require_admin",
            "the per-user part registers Active Setup in HKLM and copies to Program Files, which needs administrator rights; turn Require administrator on",
        ));
    }
    if PerUser::active_setup_version(&project.app).is_none() {
        out.push(Diagnostic::error(
            "app.version",
            "the per-user part needs a version of up to four numbers and a numeric revision, for Active Setup to compare",
        ));
    } else if project
        .app
        .revision
        .trim()
        .parse::<u32>()
        .is_ok_and(|r| r > 99)
    {
        out.push(Diagnostic::warning(
            "app.revision",
            "Active Setup takes a revision up to 99; a higher one can look older than an earlier build",
        ));
    }
    if !pu.key.trim().is_empty() && pu.key_for(&project.app) != pu.key.trim() {
        out.push(Diagnostic::error(
            "per_user.key",
            "the Active Setup key may only have letters, digits, dots, dashes and underscores",
        ));
    }
    for (i, v) in pu.registry.iter().enumerate() {
        let at = format!("per_user.registry[{i}]");
        match v.hkcu_key() {
            None => out.push(Diagnostic::error(
                format!("{at}.key"),
                format!(
                    "`{}` is not under HKCU; machine-wide values belong in the install steps",
                    v.key
                ),
            )),
            Some(k) if k.is_empty() => {
                out.push(Diagnostic::error(format!("{at}.key"), "the key is empty"))
            }
            Some(_) => {}
        }
        if let Some(why) = v.value_problem() {
            out.push(Diagnostic::error(format!("{at}.value"), why));
        }
    }
    for (i, f) in pu.files.iter().enumerate() {
        let at = format!("per_user.files[{i}]");
        let source = f.source.trim().replace('/', "\\");
        match relative_path_problem(&source) {
            Some(why) => out.push(Diagnostic::error(
                format!("{at}.source"),
                format!("`{}` {why}", f.source),
            )),
            None if source.is_empty() => out.push(Diagnostic::error(
                format!("{at}.source"),
                "name a file in SupportFiles\\PerUser",
            )),
            None if !has(&format!("PerUser\\{source}")) => out.push(Diagnostic::error(
                format!("{at}.source"),
                format!("`{source}` is not in SupportFiles\\PerUser"),
            )),
            None => {}
        }
        let destination = f.destination.trim();
        if !destination.is_empty()
            && let Some(why) = relative_path_problem(destination)
        {
            out.push(Diagnostic::error(
                format!("{at}.destination"),
                format!("`{destination}` {why}; it is a folder under the profile folder"),
            ));
        }
    }
    if let Some(inst) = &pu.installer {
        let file = inst.file.trim();
        if file.is_empty() {
            out.push(Diagnostic::error(
                "per_user.installer.file",
                "name the installer in Files",
            ));
        } else if let Some(why) = relative_path_problem(file) {
            out.push(Diagnostic::error(
                "per_user.installer.file",
                format!("`{file}` {why}"),
            ));
        } else if !has(file) {
            out.push(Diagnostic::error(
                "per_user.installer.file",
                format!("`{file}` is not in Files"),
            ));
        }
        if inst.success_exit_codes.is_empty() {
            out.push(Diagnostic::warning(
                "per_user.installer.success_exit_codes",
                "with no success codes every run of the installer counts as failed",
            ));
        }
        // Nothing waits for these with a time limit: a dialog would hold the install and
        // the user's logon until someone answers it.
        if inst.arguments.trim().is_empty() {
            out.push(Diagnostic::warning(
                "per_user.installer.arguments",
                "the installer runs without arguments and may wait for input at every user's logon; add its silent switches",
            ));
        }
        if pu.cleanup_on_uninstall && inst.uninstall_arguments.trim().is_empty() {
            out.push(Diagnostic::warning(
                "per_user.installer.uninstall_arguments",
                "the cleanup runs the application's uninstaller without arguments (an MSI gets /qn); add its silent switches, unless it registers a quiet uninstall command",
            ));
        }
    }
    for kind in DeploymentKind::ALL {
        for (i, action) in project.actions(kind).iter().enumerate() {
            let text = action.command.iter().chain(&action.script);
            if action.enabled
                && text
                    .flat_map(|t| ALL_USERS_COMMANDS.iter().filter(move |c| contains_ci(t, c)))
                    .next()
                    .is_some()
            {
                out.push(Diagnostic::warning(
                    format!("{}[{i}]", kind.key()),
                    "this step writes into every user's profile, and the per-user part does too; keep the settings in one place",
                ));
            }
        }
    }
}

fn contains_ci(text: &str, needle: &str) -> bool {
    text.to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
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

/// Words in many applications' names: a rule that only names one of them reaches far.
const COMMON_WORDS: &[&str] = &[
    "microsoft",
    "adobe",
    "google",
    "oracle",
    "apple",
    "intel",
    "amd",
    "nvidia",
    "dell",
    "hp",
    "lenovo",
    "java",
    "update",
    "updater",
    "runtime",
    "redistributable",
    "visual c++",
    ".net",
    "driver",
    "drivers",
    "tools",
    "tool",
    "client",
    "service",
    "services",
    "app",
    "application",
    "software",
    "setup",
    "installer",
    "plugin",
    "plug-in",
    "add-in",
    "sdk",
    "framework",
    "library",
    "office",
    "windows",
    "x64",
    "x86",
    "64-bit",
    "32-bit",
];

/// What keeps .NET from reading `pattern` as a regular expression, for the mistakes that
/// happen: brackets and parentheses that do not close, a quantifier with nothing before it,
/// a backslash at the end. A pattern this passes can still be wrong in subtler ways, which
/// Check on this computer shows.
fn regex_problem(pattern: &str) -> Option<&'static str> {
    let mut depth = 0usize;
    // Whether a quantifier may follow: something to repeat came just before.
    let mut atom = false;
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if chars.next().is_none() {
                    return Some("it ends with a lone backslash");
                }
                atom = true;
            }
            '[' => {
                // A `]` first in the class, after an optional `^`, is a literal.
                if chars.peek() == Some(&'^') {
                    chars.next();
                }
                if chars.peek() == Some(&']') {
                    chars.next();
                }
                loop {
                    match chars.next() {
                        None => return Some("a [ is never closed"),
                        Some('\\') => {
                            chars.next();
                        }
                        Some(']') => break,
                        Some(_) => {}
                    }
                }
                atom = true;
            }
            '(' => {
                depth += 1;
                // `(?:`, `(?<name>`, `(?i)` and the like.
                if chars.peek() == Some(&'?') {
                    chars.next();
                }
                atom = false;
            }
            ')' => {
                if depth == 0 {
                    return Some("a ) has no ( before it");
                }
                depth -= 1;
                atom = true;
            }
            '|' => atom = false,
            '*' | '+' | '?' => {
                if !atom {
                    return Some("a quantifier has nothing before it to repeat");
                }
                // A lazy or possessive quantifier such as `*?` is one.
                if chars.peek() == Some(&'?') {
                    chars.next();
                }
                atom = false;
            }
            '{' => {
                // `{2}`, `{2,}`, `{2,5}` repeat; anything else is a literal brace.
                let rest: String = chars.clone().take_while(|c| *c != '}').collect();
                let counted = !rest.is_empty()
                    && rest.chars().all(|c| c.is_ascii_digit() || c == ',')
                    && rest.chars().next().is_some_and(|c| c.is_ascii_digit());
                if counted {
                    if !atom {
                        return Some("a quantifier has nothing before it to repeat");
                    }
                    for _ in 0..=rest.len() {
                        chars.next();
                    }
                    atom = false;
                } else {
                    atom = true;
                }
            }
            _ => atom = true,
        }
    }
    (depth > 0).then_some("a ( is never closed")
}

/// Why a name rule would match far more than one application, if it would.
fn broad_name(name: &str, how: adtwrap_types::NameMatch, vendor: &str) -> Option<String> {
    use adtwrap_types::NameMatch;
    let name = name.trim();
    // What is left of the pattern once its wildcards and regular-expression syntax are gone.
    let letters: String = match how {
        NameMatch::Contains | NameMatch::Exact => name.to_string(),
        NameMatch::Wildcard => name.replace(['*', '?'], ""),
        NameMatch::Regex => name
            .replace("\\.", ".")
            .chars()
            .filter(|c| !"^$.*+?()[]{}|\\".contains(*c))
            .collect(),
    };
    let letters = letters.trim();
    if how == NameMatch::Exact {
        return None;
    }
    if letters.chars().filter(|c| c.is_alphanumeric()).count() < 4 {
        return Some(format!("`{name}` is very short"));
    }
    let lower = letters.to_ascii_lowercase();
    if COMMON_WORDS.contains(&lower.as_str()) {
        return Some(format!("`{name}` is in the names of many applications"));
    }
    if !vendor.trim().is_empty() && lower == vendor.trim().to_ascii_lowercase() {
        return Some(format!(
            "`{name}` is the vendor, whose other applications it matches"
        ));
    }
    None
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
                name_match,
                application_type,
                older_than,
                exe_arguments,
                ..
            } => {
                if name.trim().is_empty() {
                    // An empty name with Contains would match every application.
                    out.push(Diagnostic::error(&at, "the name to remove is empty"));
                } else if let Some(why) = (*name_match == adtwrap_types::NameMatch::Regex)
                    .then(|| regex_problem(name))
                    .flatten()
                {
                    out.push(Diagnostic::error(
                        format!("{at}.name"),
                        format!(
                            "`{}` is not a regular expression: {why}; Uninstall-ADTApplication stops with an error and the deployment fails",
                            name.trim()
                        ),
                    ));
                } else if let Some(why) = broad_name(name, *name_match, &project.app.vendor) {
                    out.push(Diagnostic::warning(
                        format!("{at}.name"),
                        format!(
                            "{why}, so the rule may remove other applications too; make it narrower, and see what it matches with Check on this computer"
                        ),
                    ));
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

/// Where a rule looks that belongs to the signed-in user, if it does.
fn per_user_place(rule: &DetectionRule) -> Option<&'static str> {
    match rule {
        DetectionRule::Registry { hive, .. }
            if matches!(
                hive.to_ascii_uppercase().as_str(),
                "HKCU" | "HKEY_CURRENT_USER"
            ) =>
        {
            Some("HKCU")
        }
        DetectionRule::File { path, .. } => {
            let p = path.to_ascii_uppercase();
            ["%LOCALAPPDATA%", "%APPDATA%", "%USERPROFILE%", "%HOMEPATH%"]
                .into_iter()
                .find(|v| p.contains(v))
                .map(|_| "the user's profile")
        }
        _ => None,
    }
}

/// The package's rules, then each variant's, judged the same way.
fn validate_detection(project: &Project, out: &mut Vec<Diagnostic>) {
    if !(project.detection.is_empty() && project.has_variant_detection()) {
        validate_detection_rules(project, out);
    }
    for (v, variant) in project.variants.iter().enumerate() {
        if variant.detection.is_empty() {
            continue;
        }
        let mut q = project.clone();
        q.detection = variant.detection.clone();
        let mut d = Vec::new();
        validate_detection_rules(&q, &mut d);
        for mut x in d {
            x.location = x
                .location
                .replacen("detection", &format!("variants[{v}].detection"), 1);
            out.push(x);
        }
    }
    validate_variants(project, out);
}

/// Names steps can use, a place for each variant, and steps for each.
fn validate_variants(project: &Project, out: &mut Vec<Diagnostic>) {
    let mut seen: Vec<(String, Option<String>)> = Vec::new();
    for (v, variant) in project.variants.iter().enumerate() {
        let at = format!("variants[{v}]");
        let name = variant.name.trim();
        if name.is_empty() {
            out.push(Diagnostic::error(
                format!("{at}.name"),
                "the variant has no name, so no step can belong to it",
            ));
            continue;
        }
        if seen.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
            out.push(Diagnostic::error(
                format!("{at}.name"),
                format!("there is another variant named `{name}`"),
            ));
        }
        if let Some(l) = variant
            .language
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            && !(l.len() == 2 && l.chars().all(|c| c.is_ascii_alphabetic()))
        {
            let why = format!("`{l}` is not a two-letter language like SV or EN");
            // It is compared with Windows' language in the scripts: anything but a language
            // there is not one spelt another way.
            let like_one = l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            out.push(if like_one {
                Diagnostic::warning(format!("{at}.language"), why)
            } else {
                Diagnostic::error(format!("{at}.language"), why)
            });
        }
        let cond = variant.deploy_condition();
        if cond.is_none() {
            out.push(Diagnostic::warning(
                &at,
                "the variant names no architecture or language, so it applies on every computer",
            ));
        } else if let Some((other, _)) = seen.iter().find(|(_, c)| *c == cond) {
            out.push(Diagnostic::warning(
                &at,
                format!("`{other}` applies on the same computers"),
            ));
        }
        let used = DeploymentKind::ALL.iter().any(|k| {
            project.actions(*k).iter().any(|a| {
                a.variant
                    .as_deref()
                    .is_some_and(|n| n.trim().eq_ignore_ascii_case(name))
            })
        });
        if !used {
            out.push(Diagnostic::warning(
                &at,
                format!("no step belongs to `{name}`"),
            ));
        }
        seen.push((name.to_string(), cond));
    }
    for kind in DeploymentKind::ALL {
        for (i, a) in project.actions(kind).iter().enumerate() {
            if let Some(n) = a
                .variant
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                && project.variant(n).is_none()
            {
                out.push(Diagnostic::error(
                    format!("{}[{i}].variant", kind.key()),
                    format!("there is no variant named `{n}`"),
                ));
            }
        }
    }
}

fn validate_detection_rules(project: &Project, out: &mut Vec<Diagnostic>) {
    if project.detection.is_empty() {
        out.push(Diagnostic::warning(
            "detection",
            "there are no detection rules",
        ));
        return;
    }
    // A package installed as SYSTEM is detected as SYSTEM: the current user's registry and
    // profile folders are SYSTEM's own then, so the rule never finds what the user has.
    if project.deployment.install_as.is_system() {
        for (i, rule) in project.detection.iter().enumerate() {
            if let Some(where_) = per_user_place(rule) {
                out.push(Diagnostic::warning(
                    format!("detection[{i}]"),
                    format!(
                        "looks in {where_}, but detection runs as SYSTEM for a package installed as SYSTEM; look in HKLM or a machine folder, or install for the user"
                    ),
                ));
            }
        }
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
        validate_rule(
            rule,
            &format!("detection[{i}]"),
            Some(project.app.version.trim()),
            out,
        );
    }
}

/// What is wrong with one detection rule at `at`. With `app_version`, a rule for an MSI
/// version is checked against the package's version as well.
fn validate_rule(
    rule: &DetectionRule,
    at: &str,
    app_version: Option<&str>,
    out: &mut Vec<Diagnostic>,
) {
    let at = at.to_string();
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
            match version.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                    Some(v) if !is_version(v) => out.push(Diagnostic::warning(
                        &at,
                        "the version is not dotted numbers",
                    )),
                    // A new version started without its installer keeps the old rule, which
                    // the old version still passes: the new one would never install.
                    Some(v)
                        if app_version
                            .is_some_and(|a| is_version(a) && four_parts(v) != four_parts(a)) =>
                    {
                        out.push(Diagnostic::warning(
                            &at,
                            format!(
                                "checks for version {v}, but the package is version {}; set the version (and product code) of the new installer",
                                app_version.unwrap_or_default()
                            ),
                        ))
                    }
                    _ => {}
                }
        }
        DetectionRule::Registry {
            key, check, data, ..
        } => {
            if matches!(check, RegistryCheck::Integer(_))
                && data.as_deref().unwrap_or("").trim().parse::<i64>().is_err()
            {
                out.push(Diagnostic::error(
                    &at,
                    "the value to compare with must be a whole number",
                ));
            }
            // Without a number in it the rule never matches.
            if matches!(check, RegistryCheck::Version(_))
                && !data
                    .as_deref()
                    .unwrap_or("")
                    .contains(|c: char| c.is_ascii_digit())
            {
                out.push(Diagnostic::error(
                    &at,
                    "the value to compare with must be a version such as 1.2.3",
                ));
            }
            if key.trim().is_empty() {
                out.push(Diagnostic::warning(&at, "the registry key is empty"));
            } else if key.to_ascii_uppercase().contains("{GUID}") {
                out.push(Diagnostic::warning(
                    &at,
                    "replace {GUID} with the key of the app's uninstall entry (Add/Remove Programs), e.g. {5C6F8543-...}",
                ));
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
            } else if matches!(check, FileCheck::SizeMb(_))
                && !value
                    .as_deref()
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .is_some_and(f64::is_finite)
            {
                out.push(Diagnostic::error(
                    &at,
                    "the size to compare with must be a number of MB",
                ));
            }
        }
        DetectionRule::Script { script } => {
            if script.trim().is_empty() {
                out.push(Diagnostic::warning(&at, "the script is empty"));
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

/// A dotted version as four numbers, so 24.09 and 24.9.0.0 compare equal.
fn four_parts(v: &str) -> [u64; 4] {
    let mut out = [0; 4];
    for (slot, part) in out.iter_mut().zip(v.split('.')) {
        *slot = part.parse().unwrap_or(0);
    }
    out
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

    #[test]
    fn a_return_code_means_one_thing_and_a_hard_restart_is_a_restart() {
        let errors = |p: &Project| {
            run(p, &["7z.msi"])
                .into_iter()
                .filter(|d| {
                    d.location.starts_with("deployment.")
                        && d.severity == adtwrap_types::Severity::Error
                })
                .map(|d| d.message)
                .collect::<Vec<_>>()
        };
        let mut p = project();
        assert!(errors(&p).is_empty());
        p.deployment.hard_reboot_exit_codes.push(194);
        assert!(
            errors(&p)
                .iter()
                .any(|m| m.contains("194 is not a restart code"))
        );
        p.deployment.hard_reboot_exit_codes.pop();
        p.deployment.failure_exit_codes = vec![3010];
        assert!(
            errors(&p)
                .iter()
                .any(|m| m.contains("3010 is also in reboot exit codes"))
        );
    }

    #[test]
    fn detection_in_the_users_profile_warns_for_a_system_package() {
        let flagged = |p: &Project| {
            run(p, &["7z.msi"])
                .iter()
                .any(|d| d.location == "detection[0]" && d.message.contains("runs as SYSTEM"))
        };
        let mut p = project();
        p.detection = vec![DetectionRule::Registry {
            hive: "HKCU".into(),
            key: r"Software\Postman".into(),
            value: None,
            check: adtwrap_types::RegistryCheck::Exists,
            data: None,
            wow6432: false,
        }];
        assert!(flagged(&p));
        p.detection = vec![DetectionRule::File {
            path: r"%LocalAppData%\Postman".into(),
            file: "Postman.exe".into(),
            check: adtwrap_types::FileCheck::Exists,
            value: None,
            wow6432: false,
        }];
        assert!(flagged(&p));
        // Installed for the user, the rule runs as the user and is right.
        p.deployment.install_as = adtwrap_types::InstallAs::User;
        assert!(!flagged(&p));
    }

    #[test]
    fn detection_that_lags_the_version_or_cannot_compare_is_flagged() {
        let files = ["7z.msi"];
        // 24.09.00.0 is 24.09: nothing to say.
        assert!(run(&project(), &files).is_empty());
        let mut p = project();
        p.app.version = "25.01".into();
        let d = run(&p, &files);
        assert!(
            d.iter()
                .any(|d| !d.is_error() && d.to_string().contains("package is version 25.01")),
            "{d:?}"
        );

        let mut p = project();
        p.detection = vec![
            DetectionRule::Registry {
                hive: "HKLM".into(),
                key: r"SOFTWARE\7-Zip".into(),
                value: Some("N".into()),
                check: RegistryCheck::Integer(VersionOp::Equals),
                data: Some("1.5".into()),
                wow6432: false,
            },
            DetectionRule::File {
                path: r"%ProgramFiles%\7-Zip".into(),
                file: "7z.exe".into(),
                check: FileCheck::SizeMb(VersionOp::GreaterThan),
                value: Some("big".into()),
                wow6432: false,
            },
        ];
        let errors: Vec<_> = run(&p, &files)
            .into_iter()
            .filter(|d| d.is_error())
            .collect();
        assert_eq!(errors.len(), 2, "{errors:?}");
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
    fn a_prerequisite_needs_an_offline_installer_and_rules_that_find_it() {
        use adtwrap_types::{Prerequisite, RegistryCheck};
        let files = [
            "7z.msi",
            r"Prereqs\VC_redist.x64.exe",
            r"Prereqs\MicrosoftEdgeWebview2Setup.exe",
        ];
        let found = |p: &Project| {
            run(p, &files)
                .into_iter()
                .filter(|d| d.location.starts_with("prerequisites"))
                .map(|d| {
                    (
                        d.location,
                        d.severity == adtwrap_types::Severity::Error,
                        d.message,
                    )
                })
                .collect::<Vec<_>>()
        };
        let vc = Prerequisite {
            name: "Visual C++".into(),
            file: r"Prereqs\VC_redist.x64.exe".into(),
            arguments: Some("/install /quiet /norestart".into()),
            detection: vec![DetectionRule::Registry {
                hive: "HKLM".into(),
                key: r"SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64".into(),
                value: Some("Version".into()),
                check: RegistryCheck::Version(VersionOp::GreaterThanOrEqual),
                data: Some("14.44.35211.0".into()),
                wow6432: false,
            }],
            ..Default::default()
        };
        let mut p = project();
        p.prerequisites.push(vc.clone());
        assert_eq!(found(&p), vec![]);

        // Missing rules, a missing file, a bootstrapper, an unknown variant, no arguments.
        p.prerequisites[0].detection.clear();
        p.prerequisites.push(Prerequisite {
            file: r"Prereqs\MicrosoftEdgeWebview2Setup.exe".into(),
            variant: Some("arm".into()),
            ..vc.clone()
        });
        p.prerequisites.push(Prerequisite {
            file: r"Prereqs\gone.msi".into(),
            ..vc.clone()
        });
        p.prerequisites.push(Prerequisite {
            arguments: None,
            ..vc.clone()
        });
        let f = found(&p);
        let has = |loc: &str, error: bool, text: &str| {
            f.iter()
                .any(|(l, e, m)| l == loc && *e == error && m.contains(text))
        };
        assert!(
            has(
                "prerequisites[0].detection",
                true,
                "installed again at every installation"
            ),
            "{f:#?}"
        );
        assert!(
            has("prerequisites[1].file", true, "WebView2 bootstrapper"),
            "{f:#?}"
        );
        assert!(
            has("prerequisites[1].variant", true, "no variant named `arm`"),
            "{f:#?}"
        );
        assert!(
            has("prerequisites[2].file", true, "is not in Files"),
            "{f:#?}"
        );
        assert!(
            has("prerequisites[3].arguments", false, "has no arguments"),
            "{f:#?}"
        );
        assert!(
            has("prerequisites[3].file", false, "another prerequisite"),
            "{f:#?}"
        );
        // An MSI gets the toolkit's silent options: no arguments needed.
        assert!(!has(
            "prerequisites[2].arguments",
            false,
            "has no arguments"
        ));

        // A rule in HKCU finds SYSTEM's; a user package cannot install most of them.
        let mut p = project();
        let mut hkcu = vc.clone();
        if let DetectionRule::Registry { hive, .. } = &mut hkcu.detection[0] {
            *hive = "HKCU".into();
        }
        p.prerequisites.push(hkcu);
        assert!(
            found(&p)
                .iter()
                .any(|(l, e, _)| l == "prerequisites[0].detection[0]" && !e)
        );
        p.deployment.install_as = adtwrap_types::InstallAs::User;
        p.deployment.require_admin = false;
        let f = found(&p);
        assert!(
            f.iter()
                .any(|(l, _, m)| l == "prerequisites" && m.contains("dependencies"))
        );
        assert!(
            !f.iter()
                .any(|(l, _, _)| l == "prerequisites[0].detection[0]")
        );

        assert!(web_installer("ndp481-web.exe").is_some_and(|(k, _)| k));
        assert!(web_installer("Tool-WebSetup.exe").is_some_and(|(k, _)| !k));
        assert!(web_installer("MicrosoftEdgeWebView2RuntimeInstallerX64.exe").is_none());
        assert!(web_installer("VC_redist.x64.exe").is_none());
    }

    #[test]
    fn an_uninstall_entry_rule_still_naming_guid_is_warned_about() {
        let mut p = project();
        p.detection = vec![DetectionRule::Registry {
            hive: "HKLM".into(),
            key: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{GUID}".into(),
            value: Some("DisplayVersion".into()),
            check: RegistryCheck::Version(VersionOp::GreaterThanOrEqual),
            data: Some("24.09".into()),
            wow6432: false,
        }];
        let d = run(&p, &["7z.msi"]);
        assert!(
            d.iter()
                .any(|d| d.location == "detection[0]" && d.message.contains("replace {GUID}")),
            "{d:?}"
        );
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
    fn per_user_part_is_checked() {
        use adtwrap_types::{PerUserFile, PerUserInstaller, PerUserValue, RegistryType};
        let mut p = project();
        p.per_user.registry.push(PerUserValue {
            key: r"Software\7-Zip".into(),
            name: "Theme".into(),
            value: Some("Dark".into()),
            ..Default::default()
        });
        p.per_user.files.push(PerUserFile {
            source: "7zFM.ini".into(),
            ..Default::default()
        });
        let files = ["7z.msi", r"PerUser\7zFM.ini"];
        assert_eq!(run(&p, &files), vec![]);

        // Each finding where it belongs.
        let at = |p: &Project, files: &[&str], loc: &str| -> Vec<Diagnostic> {
            run(p, files)
                .into_iter()
                .filter(|d| d.location == loc)
                .collect()
        };
        assert!(at(&p, &["7z.msi"], "per_user.files[0].source")[0].is_error());

        let mut q = p.clone();
        q.deployment.install_as = InstallAs::User;
        q.deployment.require_admin = false;
        assert!(at(&q, &files, "per_user")[0].is_error());

        let mut q = p.clone();
        q.deployment.require_admin = false;
        assert!(!at(&q, &files, "deployment.require_admin")[0].is_error());

        let mut q = p.clone();
        q.app.version = "24.09b".into();
        assert!(at(&q, &files, "app.version")[0].is_error());

        let mut q = p.clone();
        q.per_user.key = "Contoso App".into();
        assert!(at(&q, &files, "per_user.key")[0].is_error());

        let mut q = p.clone();
        q.per_user.registry[0].key = r"HKLM\Software\7-Zip".into();
        q.per_user.registry.push(PerUserValue {
            key: r"Software\7-Zip".into(),
            kind: RegistryType::DWord,
            value: Some((-1).into()),
            ..Default::default()
        });
        assert!(at(&q, &files, "per_user.registry[0].key")[0].is_error());
        assert!(at(&q, &files, "per_user.registry[1].value")[0].is_error());

        let mut q = p.clone();
        q.per_user.files[0].destination = r"..\..\Windows".into();
        assert!(at(&q, &files, "per_user.files[0].destination")[0].is_error());

        let mut q = p.clone();
        q.per_user.installer = Some(PerUserInstaller {
            file: "UserSetup.exe".into(),
            ..Default::default()
        });
        assert!(at(&q, &files, "per_user.installer.file")[0].is_error());
        // The installer can be all the package runs.
        q.install.clear();
        q.uninstall.clear();
        let d = run(&q, &["UserSetup.exe", r"PerUser\7zFM.ini"]);
        assert!(
            d.iter().all(|d| d.location == "detection" || !d.is_error()),
            "{d:?}"
        );
        assert!(
            d.iter()
                .all(|d| d.location != "install" && d.location != "uninstall")
        );

        let mut q = p.clone();
        q.install.push(Action {
            script: Some("Invoke-ADTAllUsersRegistryAction -ScriptBlock { }".into()),
            ..Action::default()
        });
        assert!(!at(&q, &files, "install[1]")[0].is_error());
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

    #[test]
    fn msi_assignments_are_read_from_the_argument_lists() {
        let a = Action::command(Phase::Main, "Start-ADTMsiProcess", "x")
            .with(
                "AdditionalArgumentList",
                ParamValue::Array(vec![
                    "allusers=1 INSTALLDIR=\"C:\\Program Files\\App\" /qn".into(),
                    "EMPTY=\"\"".into(),
                ]),
            )
            .with("ArgumentList", "/i x.msi SERVER=srv01");
        assert_eq!(
            msi_assignments(&a),
            [
                ("ALLUSERS".to_string(), "1".to_string()),
                ("INSTALLDIR".into(), "C:\\Program Files\\App".into()),
                ("EMPTY".into(), String::new()),
                ("SERVER".into(), "srv01".into()),
            ]
        );
    }

    #[test]
    fn allusers_that_installs_per_user_is_warned_about() {
        let warned = |p: &Project| {
            run(p, &["7z.msi"])
                .iter()
                .any(|d| d.location == "install[0]")
        };
        let mut p = project();
        // No source record: nothing is known about the MSI.
        assert!(!warned(&p));
        p.source = Some(adtwrap_types::SourceInfo {
            file: "7z.msi".into(),
            properties: [("MSIRMSHUTDOWN".to_string(), "2".to_string())].into(),
            ..Default::default()
        });
        assert!(warned(&p), "the MSI sets no ALLUSERS");
        let with = |p: &mut Project, args: &str| {
            let a = std::mem::take(&mut p.install[0]);
            p.install[0] = a.with("AdditionalArgumentList", args);
        };
        with(&mut p, "ALLUSERS=1");
        assert!(!warned(&p));
        with(&mut p, "ALLUSERS=\"\"");
        assert!(warned(&p));
        with(&mut p, "ALLUSERS=2 MSIINSTALLPERUSER=1");
        assert!(warned(&p));
        with(&mut p, "ALLUSERS=2");
        assert!(!warned(&p));
        p.install[0].params.shift_remove("AdditionalArgumentList");
        p.source
            .as_mut()
            .unwrap()
            .properties
            .insert("ALLUSERS".into(), "1".into());
        assert!(!warned(&p));
    }

    #[test]
    fn advertised_shortcuts_need_disableadvtshortcuts() {
        let mut p = project();
        p.source = Some(adtwrap_types::SourceInfo {
            file: "7z.msi".into(),
            shortcuts: vec![adtwrap_types::SourceShortcut {
                name: "7-Zip".into(),
                location: "Start menu".into(),
                target: "7zFM.exe".into(),
                advertised: true,
            }],
            ..Default::default()
        });
        let warned = |p: &Project| {
            run(p, &["7z.msi"])
                .iter()
                .any(|d| d.location == "source.shortcuts")
        };
        assert!(warned(&p));
        let install = std::mem::take(&mut p.install[0]);
        p.install[0] = install.with("AdditionalArgumentList", "disableadvtshortcuts=1");
        assert!(!warned(&p));
        p.source.as_mut().unwrap().shortcuts[0].advertised = false;
        p.install[0].params.shift_remove("AdditionalArgumentList");
        assert!(!warned(&p));
    }

    #[test]
    fn a_licence_key_in_the_arguments_is_flagged_until_hidden() {
        let at = |p: &Project| {
            run(p, &["7z.msi", "setup.exe"])
                .into_iter()
                .filter(|d| d.message.contains("licence key"))
                .map(|d| d.location)
                .collect::<Vec<_>>()
        };
        let mut p = project();
        assert!(at(&p).is_empty());
        p.install[0] = p.install[0]
            .clone()
            .with("AdditionalArgumentList", "PIDKEY=ABCDE-12345");
        assert_eq!(at(&p), ["install[0].params.AdditionalArgumentList"]);
        p.install[0] = p.install[0].clone().with("SecureArgumentList", true);
        assert!(at(&p).is_empty());
        // The MSI's own log still has it.
        assert!(
            run(&p, &["7z.msi"])
                .iter()
                .any(|d| d.location == "install[0].params.AdditionalArgumentList"
                    && d.message.contains("Windows Installer's own log"))
        );
        // A script step cannot hide anything, and is not looked at.
        p.install.push(
            Action::command(Phase::Post, "Write-ADTLogEntry", "x").with("Message", "PASSWORD=1"),
        );
        assert!(at(&p).is_empty());
        p.install.push(
            Action::command(Phase::Post, "Start-ADTProcess", "x")
                .with("FilePath", "setup.exe")
                .with(
                    "ArgumentList",
                    ParamValue::Array(vec!["/S".into(), "/serialnumber=1".into()]),
                ),
        );
        assert_eq!(at(&p), ["install[2].params.ArgumentList"]);
    }

    #[test]
    fn a_regular_expression_that_does_not_parse_is_an_error() {
        for bad in [
            "([", "(abc", "abc)", "*abc", "a|+b", "abc\\", "[a-z", "(?:x", "{2}x",
        ] {
            assert!(regex_problem(bad).is_some(), "{bad}");
        }
        for good in [
            "^7-Zip \\d+",
            "^Microsoft \\.NET (Host|Runtime) - 8\\.",
            "[]a]",
            "[^]]+",
            "a{2,5}b",
            "(?i)zip",
            "(?<n>x)+?",
            "a{x}",
            "\\(x\\)",
            "x*?",
        ] {
            assert_eq!(regex_problem(good), None, "{good}");
        }
        let mut p = project();
        p.upgrade.push(UpgradeRule::Name {
            name: "7-Zip ([".into(),
            name_match: adtwrap_types::NameMatch::Regex,
            application_type: ApplicationType::Msi,
            older_than: None,
            exe_arguments: None,
            description: None,
        });
        let d = run(&p, &["7z.msi"]);
        assert!(d.iter().any(|d| d.location == "upgrade[0].name"
            && d.severity == adtwrap_types::Severity::Error
            && d.message.contains("never closed")));
    }

    #[test]
    fn a_per_user_setup_names_the_app_to_close() {
        let mut p = project();
        let warned = |p: &Project| {
            run(p, &["7z.msi"])
                .iter()
                .any(|d| d.location == "behaviour.processes_to_close")
        };
        assert!(!warned(&p));
        p.deployment.install_as = adtwrap_types::InstallAs::User;
        assert!(warned(&p));
        p.behaviour.processes_to_close = vec![ProcessToClose::Name("Code".into())];
        assert!(!warned(&p));
    }

    #[test]
    fn success_codes_without_zero_are_pointed_out() {
        let mut p = project();
        let warned = |p: &Project| {
            run(p, &["7z.msi"]).iter().any(|d| {
                d.location == "deployment.success_exit_codes" && d.message.contains("add 0")
            })
        };
        assert!(!warned(&p));
        p.deployment.success_exit_codes = vec![42];
        assert!(warned(&p));
    }

    #[test]
    fn a_broad_uninstall_by_name_is_pointed_out() {
        let mut p = project();
        p.uninstall[0] = Action::command(Phase::Main, "Uninstall-ADTApplication", "x")
            .with("Name", "Git")
            .with("ApplicationType", "EXE");
        let warned = |p: &Project| {
            run(p, &["7z.msi"])
                .iter()
                .any(|d| d.location == "uninstall[0].params.Name")
        };
        assert!(warned(&p));
        p.uninstall[0] = p.uninstall[0].clone().with("NameMatch", "Exact");
        assert!(!warned(&p));
    }

    #[test]
    fn a_broad_upgrade_rule_is_pointed_out() {
        use adtwrap_types::NameMatch::{Contains, Exact, Regex, Wildcard};
        let v = "Igor Pavlov";
        for (name, how) in [
            ("7z", Contains),
            ("Microsoft", Contains),
            ("visual C++", Contains),
            ("Igor Pavlov", Contains),
            ("*Update*", Wildcard),
            ("a*", Wildcard),
            ("^.*$", Regex),
            ("^Java", Regex),
        ] {
            assert!(broad_name(name, how, v).is_some(), "{name}");
        }
        for (name, how) in [
            ("7-Zip", Contains),
            ("7z", Exact),
            ("Microsoft", Exact),
            ("7-Zip *(x64*", Wildcard),
            ("^7-Zip \\d", Regex),
        ] {
            assert!(broad_name(name, how, v).is_none(), "{name}");
        }
        let mut p = project();
        p.upgrade.push(UpgradeRule::Name {
            name: "Microsoft".into(),
            name_match: Contains,
            application_type: ApplicationType::Msi,
            older_than: None,
            exe_arguments: None,
            description: None,
        });
        assert!(
            run(&p, &["7z.msi"])
                .iter()
                .any(|d| d.location == "upgrade[0].name" && d.message.contains("many applications"))
        );
    }

    #[test]
    fn shared_dependencies_name_something_both_tools_can_use() {
        let at = |p: &Project| {
            let mut v: Vec<String> = run(p, &["7z.msi"])
                .into_iter()
                .filter(|d| {
                    d.location.starts_with("requirements") || d.location.starts_with("dependencies")
                })
                .map(|d| d.location)
                .collect();
            v.sort();
            v
        };
        let mut p = project();
        assert!(at(&p).is_empty());
        let dep =
            |pkg: Option<&str>, id: Option<&str>, cm: Option<&str>| adtwrap_types::Dependency {
                package: pkg.map(Into::into),
                intune_app_id: id.map(Into::into),
                configmgr_application: cm.map(Into::into),
                auto_install: true,
            };
        p.dependencies = vec![
            dep(Some(r"Microsoft\Runtime"), None, None),
            dep(None, None, None),
            dep(None, Some("not-a-guid"), None),
            dep(Some("Runtime"), None, None),
            dep(
                Some(r"Contoso\Agent\2.1"),
                Some("11111111-2222-3333-4444-555555555555"),
                Some("Contoso Agent"),
            ),
        ];
        p.requirements.min_processors = Some(0);
        assert_eq!(
            at(&p),
            [
                "dependencies[1]",
                "dependencies[2]",
                "dependencies[2].intune_app_id",
                "dependencies[3].package",
                "requirements.min_processors",
            ]
        );
        p.dependencies.clear();
        p.requirements = Default::default();
        p.intune.min_memory_mb = Some(1024);
        assert_eq!(at(&p), ["requirements"]);
    }

    #[test]
    fn variants_need_names_places_and_steps() {
        use adtwrap_types::{Variant, VariantArch};
        let at = |p: &Project| {
            let mut v: Vec<String> = run(p, &["7z.msi"])
                .into_iter()
                .filter(|d| d.location.starts_with("variants") || d.location.ends_with(".variant"))
                .map(|d| d.location)
                .collect();
            v.sort();
            v
        };
        let mut p = project();
        p.variants = vec![
            Variant {
                name: "x64".into(),
                arch: Some(VariantArch::X64),
                ..Default::default()
            },
            Variant {
                name: "X64".into(),
                arch: Some(VariantArch::X64),
                ..Default::default()
            },
            Variant {
                name: "".into(),
                ..Default::default()
            },
            Variant {
                name: "sv".into(),
                language: Some("swe".into()),
                ..Default::default()
            },
        ];
        p.install[0].variant = Some("x64".into());
        p.uninstall[0].variant = Some("arm".into());
        assert_eq!(
            at(&p),
            [
                "uninstall[0].variant",
                "variants[1]",
                "variants[1].name",
                "variants[2].name",
                "variants[3]",
                "variants[3].language",
            ]
        );
        // What cannot be a language stops the build, and is no code in the script either.
        p.variants[3].language = Some("sv\u{2019} -or $(calc) -or \u{2019}".into());
        assert!(
            run(&p, &["7z.msi"])
                .iter()
                .any(|d| d.is_error() && d.location == "variants[3].language")
        );
        let cond = p.variants[3].deploy_condition().unwrap();
        assert!(cond.contains("SV\u{2019}\u{2019} -OR"), "{cond}");
        // A variant's own rules are checked like the package's.
        p.variants = vec![Variant {
            name: "x64".into(),
            arch: Some(VariantArch::X64),
            detection: vec![DetectionRule::Msi {
                product_code: "nope".into(),
                version: None,
                op: VersionOp::GreaterThanOrEqual,
            }],
            ..Default::default()
        }];
        p.uninstall[0].variant = None;
        assert_eq!(at(&p), ["variants[0].detection[0]"]);
    }

    #[test]
    fn welcome_deadline_and_ignored_options() {
        for ok in ["2026-12-31", "2026-12-31T18:00", "2026-01-05T08:30:00"] {
            assert!(is_iso_deadline(ok), "{ok}");
        }
        for bad in [
            "31/12/2026",
            "2026-13-01",
            "2026-12-31 18:00",
            "2026-12-31T25:00",
            "",
        ] {
            assert!(!is_iso_deadline(bad), "{bad}");
        }
        let mut p = project();
        p.behaviour.processes_to_close.clear();
        p.behaviour.defer_deadline = Some("12/31/2026".into());
        p.behaviour.defer_only_when_running = true;
        p.behaviour.prompt_to_save = true;
        p.behaviour.check_disk_space = false;
        p.behaviour.required_disk_mb = Some(500);
        let d = run(&p, &["7z.msi"]);
        let at = |loc: &str| d.iter().filter(|x| x.location == loc).count();
        assert_eq!(at("behaviour.defer_deadline"), 1);
        assert_eq!(at("behaviour.defer_only_when_running"), 1);
        assert_eq!(at("behaviour.prompt_to_save"), 1);
        assert_eq!(at("behaviour.required_disk_mb"), 1);
        p.behaviour.defer_deadline = Some("2026-12-31".into());
        assert_eq!(
            run(&p, &["7z.msi"])
                .iter()
                .filter(|x| x.location == "behaviour.defer_deadline")
                .count(),
            0
        );
    }

    #[test]
    fn configmgr_run_times_and_names() {
        let at = |p: &Project| {
            run(p, &["7z.msi"])
                .into_iter()
                .filter(|d| d.location.starts_with("configmgr"))
                .map(|d| d.location)
                .collect::<Vec<_>>()
        };
        let mut p = project();
        assert!(at(&p).is_empty());
        p.configmgr.max_run_minutes = Some(10);
        assert_eq!(
            at(&p),
            [
                "configmgr.max_run_minutes",
                "configmgr.estimated_run_minutes"
            ]
        );
        p.configmgr.max_run_minutes = Some(120);
        p.configmgr.estimated_run_minutes = Some(30);
        p.configmgr
            .supersedes
            .push(adtwrap_types::CmSupersedence::default());
        assert_eq!(at(&p), ["configmgr.supersedes[0]"]);
    }

    #[test]
    fn configmgr_deployments() {
        use adtwrap_types::{CmDeployment, CmPurpose, Severity};
        let mut p = project();
        let to = |name: &str| CmDeployment {
            collection: name.into(),
            ..Default::default()
        };
        p.configmgr.deployments = vec![to("Pilot"), to(" "), to("pilot")];
        p.configmgr.deployments[0].deadline_days = Some(2);
        let d: Vec<_> = run(&p, &["7z.msi"])
            .into_iter()
            .filter(|d| d.location.starts_with("configmgr.deployments"))
            .map(|d| (d.location, d.severity))
            .collect();
        assert_eq!(
            d,
            [
                ("configmgr.deployments[0]".to_string(), Severity::Warning),
                ("configmgr.deployments[1]".to_string(), Severity::Warning),
                ("configmgr.deployments[2]".to_string(), Severity::Error),
            ]
        );
        p.configmgr.deployments.truncate(1);
        p.configmgr.deployments[0].purpose = CmPurpose::Required;
        p.configmgr.deployments[0].create = Some(adtwrap_types::CmNewCollection {
            ad_groups: vec!["CORP\\App-Pilot".into(), "App-Pilot".into(), " ".into()],
            folder: Some("Apps\\..".into()),
            ..Default::default()
        });
        let d: Vec<_> = run(&p, &["7z.msi"])
            .into_iter()
            .filter(|d| d.location.starts_with("configmgr.deployments"))
            .map(|d| (d.location, d.severity))
            .collect();
        assert_eq!(
            d,
            [
                (
                    "configmgr.deployments[0].create.ad_groups[1]".to_string(),
                    Severity::Error
                ),
                (
                    "configmgr.deployments[0].create.ad_groups[2]".to_string(),
                    Severity::Warning
                ),
                (
                    "configmgr.deployments[0].create.folder".to_string(),
                    Severity::Error
                ),
            ]
        );
        p.configmgr.deployments[0].create = Some(adtwrap_types::CmNewCollection {
            ad_groups: vec!["CORP\\App-Pilot".into()],
            folder: Some("Apps\\Pilot".into()),
            ..Default::default()
        });
        assert!(
            run(&p, &["7z.msi"])
                .iter()
                .all(|d| !d.location.starts_with("configmgr.deployments"))
        );
    }
}
