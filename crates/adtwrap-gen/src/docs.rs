//! The documents in `Documentation\`: deployment notes, the packaging report and the
//! changelog entry. NOTES.md is the packager's own and is only created, never rewritten.

use adtwrap_types::{
    Action, DeploymentKind, DetectionRule, FileCheck, Phase, Project, RegistryCheck,
};
use minijinja::{Environment, context};
use serde::Serialize;

use crate::Error;

const README_DEPLOY: &str = include_str!("../templates/README-DEPLOY.md.j2");
const REPORT: &str = include_str!("../templates/PACKAGING-REPORT.md.j2");

pub const NOTES_TEMPLATE: &str = "\
## Overview


## Prerequisites

<!-- What must be on the computer first, and how it gets there: the package installs its prerequisites (Actions step) and nothing else. -->

## Installer quirks


## Known issues


## Test results


## Handover to next version

";

/// Everything the documents need beyond the project itself.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct DocsInfo {
    pub package_name: String,
    pub date: String,
    pub packager: String,
    pub machine: String,
    pub generator: String,
    pub psadt_version: String,
    pub psadt_source: String,
    pub template: String,
    pub intune: bool,
    pub sccm: bool,
    #[serde(default)]
    pub workspaceone: bool,
    pub content_share: Option<String>,
    pub intunewin: String,
    /// `Release\WorkspaceONE\<package>.zip`, the file name only.
    #[serde(default)]
    pub workspaceone_zip: String,
    /// `Release\WorkspaceONE\Detect-<App>-WS1.ps1`, the file name only.
    #[serde(default)]
    pub workspaceone_detect: String,
    pub detect_script: String,
    pub log_path: String,
    pub warnings: Vec<String>,
    pub tests: Vec<TestRun>,
    /// The installers in `Files`, hashed and checked when the package was built.
    #[serde(default)]
    pub installers: Vec<InstallerFile>,
    /// Where the review stands: who approved this build, or that nobody has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<String>,
    /// How `adtwrap.toml` differs from the previous version's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<VersionChanges>,
}

/// The lines of `adtwrap.toml` that differ from the previous version's.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct VersionChanges {
    /// The previous version, e.g. `24.08`.
    pub from: String,
    /// `- old line`, `+ new line`, and `...` between parts far apart.
    pub lines: Vec<String>,
}

/// The lines that differ between `old` and `new`, as `- ` and `+ ` lines in order, with
/// `...` between changes that are not next to each other. Empty when they are the same.
/// Files over 4000 lines are compared as a whole: one removed, one added.
pub fn line_diff(old: &str, new: &str) -> Vec<String> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    if a == b {
        return Vec::new();
    }
    if a.len() > 4000 || b.len() > 4000 {
        return vec!["- (the previous file)".into(), "+ (this file)".into()];
    }
    // The longest common subsequence, from the end.
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    let mut gap = false;
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            gap = true;
            i += 1;
            j += 1;
            continue;
        }
        if gap && !out.is_empty() {
            out.push("...".to_string());
        }
        gap = false;
        // A removed line before the one added in its place.
        if i < n && (j == m || lcs[i + 1][j] >= lcs[i][j + 1]) {
            out.push(format!("- {}", a[i]));
            i += 1;
        } else {
            out.push(format!("+ {}", b[j]));
            j += 1;
        }
    }
    out
}

/// An installer that goes into the package, for the security review.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct InstallerFile {
    /// Relative to `Files`.
    pub file: String,
    pub sha256: String,
    /// Who the certificate names, valid or not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer: Option<String>,
    /// `valid`, `not signed`, or `not valid: ` and Windows' reason.
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
pub struct TestRun {
    pub when: String,
    pub place: String,
    pub kind: String,
    pub mode: String,
    pub exit_code: i64,
    pub detection: String,
    /// How long the deployment took, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// What the step changed on the machine (Windows Sandbox only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint: Option<adtwrap_types::footprint::Footprint>,
    /// A check the step made besides its deployment (Windows Sandbox only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<CheckResult>,
    /// A screenshot of the sandbox desktop, relative to `Documentation`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<String>,
    /// Detection rules suggested by what a first install added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggestions: Vec<adtwrap_types::footprint::DetectionSuggestion>,
    /// The entries a first install added to Add/Remove Programs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uninstall_entries: Vec<adtwrap_types::footprint::UninstallEntry>,
    /// The programs a first install added that people start, by file name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub programs: Vec<String>,
    /// The run's logs zipped (Windows Sandbox only), relative to `Documentation`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logs: Option<String>,
}

/// The outcome of a test step's check.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct CheckResult {
    /// What was checked, e.g. "Uninstall when nothing is installed".
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Serialize)]
struct Step {
    phase: &'static str,
    enabled: bool,
    summary: String,
}

#[derive(Serialize)]
struct StepGroup {
    name: &'static str,
    items: Vec<Step>,
}

/// "1 line", "3 lines".
fn lines(s: &str) -> String {
    match s.lines().count() {
        1 => "1 line".into(),
        n => format!("{n} lines"),
    }
}

/// `s` on one line, saying what it says and nothing in Markdown. Test results come back from
/// the sandbox, where the tested installer can write them, and the report is what a package
/// is approved by.
fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let line = one_line(s);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        // A backslash is one, except before a mark it would take the meaning from.
        if c == '\\' && chars.peek().is_some_and(char::is_ascii_punctuation) {
            out.push('\\');
        }
        if matches!(c, '`' | '*' | '[' | ']' | '<' | '>' | '|' | '~') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `s` on one line, for between backticks.
fn code(s: &str) -> String {
    one_line(s).replace('`', "'")
}

fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{2028}' | '\u{2029}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect()
}

fn env() -> Environment<'static> {
    let mut env = Environment::new();
    env.set_trim_blocks(true);
    env.add_filter("plain", |s: String| plain(&s));
    env.add_filter("code", |s: String| code(&s));
    env.add_template("deploy", README_DEPLOY)
        .expect("template parses");
    env.add_template("report", REPORT).expect("template parses");
    env
}

pub fn readme_deploy(project: &Project, info: &DocsInfo) -> Result<String, Error> {
    render("deploy", project, info)
}

pub fn packaging_report(project: &Project, info: &DocsInfo) -> Result<String, Error> {
    render("report", project, info)
}

fn render(name: &str, p: &Project, info: &DocsInfo) -> Result<String, Error> {
    let steps: Vec<StepGroup> = DeploymentKind::ALL
        .iter()
        .map(|k| StepGroup {
            name: k.psadt(),
            items: p
                .actions(*k)
                .iter()
                .map(|a| Step {
                    phase: phase_name(a.phase),
                    enabled: a.enabled,
                    // A step of a variant says which, or two variants' steps read alike.
                    summary: match a
                        .variant
                        .as_deref()
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                    {
                        Some(v) => format!("{} (variant {v})", summarise(a)),
                        None => summarise(a),
                    },
                })
                .collect(),
        })
        .collect();
    let ctx = context! {
        app => &p.app,
        os_architectures => p.os_architectures().join(", "),
        portal => &p.portal,
        behaviour => &p.behaviour,
        source => &p.source,
        deploy_mode => p.deployment.deploy_mode.psadt(),
        commands => DeploymentKind::ALL
            .iter()
            .map(|k| (k.key(), crate::commands::line(*k, p.deployment.deploy_mode)))
            .collect::<std::collections::BTreeMap<_, _>>(),
        install_as => if p.deployment.install_as.is_system() { "system" } else { "user" },
        per_user => p.per_user.is_active().then(|| {
            let key = p.per_user.key_for(&p.app);
            context! {
                stub => crate::per_user::stub_name(p),
                version => adtwrap_types::PerUser::active_setup_version(&p.app).unwrap_or_default(),
                registry => p.per_user.registry.len(),
                files => p.per_user.files.len(),
                installer => p.per_user.installer.as_ref().map(|i| i.file.clone()),
                cleanup => p.per_user.cleanup_on_uninstall,
                key,
            }
        }),
        require_admin => p.deployment.require_admin,
        app_success => &p.deployment.success_exit_codes,
        app_reboot => &p.deployment.reboot_exit_codes,
        return_rows => return_rows(p),
        processes => p.behaviour.processes_to_close.iter().map(|x| x.name().to_string()).collect::<Vec<_>>(),
        detection => p.detection.iter().map(describe_rule).chain(
            p.variants.iter().filter(|v| v.is_limited()).flat_map(|v| {
                v.detection.iter().map(move |r| format!("On {} only: {}", v.describe(), describe_rule(r)))
            })
        ).collect::<Vec<_>>(),
        variants => p.variants.iter().map(|v| format!("`{}`: {}", v.name.trim(), v.describe())).collect::<Vec<_>>(),
        prerequisites => p.prerequisites.iter().map(|x| context! {
            name => if x.name.trim().is_empty() { x.file_name().to_string() } else { x.name.trim().to_string() },
            file => x.file.trim().replace('/', "\\"),
            arguments => x.arguments(),
            place => x.describe_where(),
            rules => x.detection.iter().map(describe_rule).collect::<Vec<_>>(),
        }).collect::<Vec<_>>(),
        // Workspace ONE takes one code per field: the usual one first, the rest named.
        ws1_success => preferred_first(&p.deployment.success_exit_codes, 0),
        ws1_reboot => preferred_first(&p.deployment.reboot_exit_codes, 3010),
        // With a variant's own rules, only the detection script decides.
        msi_codes => p.detection.iter().filter(|_| !p.has_variant_detection()).filter_map(|r| match r {
            DetectionRule::Msi { product_code, .. } => Some(product_code.as_str()),
            _ => None,
        }).collect::<Vec<_>>(),
        configmgr => configmgr_lines(p),
        intune_lines => intune_lines(p),
        steps,
        security => security_changes(info),
        exit_notes => exit_notes(p, info),
        any_logs => info.tests.iter().any(|t| t.logs.is_some()),
        ..minijinja::Value::from_serialize(info),
    };
    let text = env()
        .get_template(name)
        .expect("registered")
        .render(ctx)
        .map_err(|e| Error::Template(e.to_string()))?;
    Ok(collapse_blank_lines(&text))
}

/// What each exit code other than success in the test runs means, once each, in the order
/// they first came.
fn exit_notes(p: &Project, info: &DocsInfo) -> Vec<String> {
    use adtwrap_types::exit_codes::{explain, is_success};
    let framework = p.source.as_ref().and_then(|s| s.framework.as_deref());
    let mut seen = std::collections::BTreeSet::new();
    info.tests
        .iter()
        .map(|t| t.exit_code)
        .filter(|c| !is_success(*c) && seen.insert(*c))
        .filter_map(|c| explain(c, framework).map(|t| format!("`{c}`: {t}")))
        .collect()
}

/// What the last tested install added or changed that a security review looks at:
/// services, scheduled tasks and firewall rules, one line each, with when it was tested.
/// `None` when no install with a footprint is recorded.
fn security_changes(info: &DocsInfo) -> Option<minijinja::Value> {
    use adtwrap_types::footprint::{Category, Change};
    let run = info
        .tests
        .iter()
        .rev()
        .find(|t| t.kind.eq_ignore_ascii_case("Install") && t.footprint.is_some())?;
    let fp = run.footprint.as_ref().expect("found with one");
    let reviewed = |l: &&adtwrap_types::footprint::FootprintLine| {
        matches!(
            l.category,
            Category::Services | Category::Tasks | Category::Firewall
        )
    };
    // In an upgrade test the install is measured after the earlier version: what that
    // version added and this one keeps (does not remove) is on the machine too.
    let removed: Vec<(Category, String)> = fp
        .lines
        .iter()
        .filter(reviewed)
        .filter(|l| l.change == Change::Removed)
        .map(|l| (l.category, l.item.to_ascii_lowercase()))
        .collect();
    let earlier = info
        .tests
        .iter()
        .filter(|t| {
            t.when == run.when
                && t.kind.starts_with("Install ")
                && t.kind.ends_with("(earlier version)")
        })
        .filter_map(|t| t.footprint.as_ref())
        .flat_map(|f| f.lines.iter())
        .filter(|l| !removed.contains(&(l.category, l.item.to_ascii_lowercase())));
    let mut seen = std::collections::HashSet::new();
    let lines: Vec<String> = fp
        .lines
        .iter()
        .chain(earlier)
        .filter(reviewed)
        .filter(|l| l.change != Change::Removed)
        .filter(|l| seen.insert((l.category, l.item.to_ascii_lowercase())))
        .map(|l| {
            let what = match l.category {
                Category::Services => "Service",
                Category::Tasks => "Scheduled task",
                _ => "Firewall rule",
            };
            let how = if l.change == Change::Added {
                "added"
            } else {
                "changed"
            };
            let detail = l.detail.split('|').map(str::trim).filter(|d| !d.is_empty());
            let detail: Vec<&str> = detail.collect();
            if detail.is_empty() {
                format!("{what} `{}`, {how}", code(&l.item))
            } else {
                format!(
                    "{what} `{}`, {how}: {}",
                    code(&l.item),
                    plain(&detail.join(", "))
                )
            }
        })
        .collect();
    Some(context! { when => &run.when, mode => &run.mode, lines })
}

/// The Intune app's requirements and dependencies, one per line, as the admin center
/// names them.
fn intune_lines(p: &Project) -> Vec<String> {
    let d = p.intune_delivery();
    let mut out = Vec::new();
    let req: Vec<String> = [
        ("Disk space required", d.min_free_disk_mb, "MB"),
        ("Physical memory required", d.min_memory_mb, "MB"),
        (
            "Minimum number of logical processors required",
            d.min_processors,
            "",
        ),
        ("Minimum CPU speed required", d.min_cpu_mhz, "MHz"),
    ]
    .into_iter()
    .filter_map(|(what, v, unit)| v.map(|v| format!("{what} {v} {unit}").trim_end().to_string()))
    .collect();
    if !req.is_empty() {
        out.push(format!("Requirements: {}.", req.join("; ")));
    }
    let deps: Vec<String> = d
        .dependencies
        .iter()
        .filter_map(|x| {
            let what = match (x.app_id.as_deref(), x.package.as_deref()) {
                (Some(id), _) if !id.trim().is_empty() => format!("app id `{}`", id.trim()),
                (_, Some(pkg)) if !pkg.trim().is_empty() => {
                    format!("`{}` as published to Intune from adtwrap", pkg.trim())
                }
                _ => return None,
            };
            Some(format!(
                "{what}{}",
                if x.auto_install {
                    " (automatically install)"
                } else {
                    ""
                }
            ))
        })
        .collect();
    if !deps.is_empty() {
        out.push(format!("Dependencies: {}.", deps.join(", ")));
    }
    out
}

/// The Configuration Manager deployment type's settings, one per line, as the console
/// names them.
fn configmgr_lines(p: &Project) -> Vec<String> {
    // A package dependency is named as the package; Publish-SCCM.ps1 has its application.
    let cm = &p.configmgr_delivery(&|pkg| Some(pkg.to_string()));
    let mut out = vec![format!(
        "User experience: installation program visibility {}{}, maximum run time {} minutes, estimated run time {} minutes.",
        cm.visibility.unwrap_or_default().cmdlet(),
        if cm.user_interaction {
            ", users may view and interact with the installation"
        } else {
            ""
        },
        cm.max_run_minutes.unwrap_or(60),
        cm.estimated_run_minutes.unwrap_or(15),
    )];
    out.push(format!(
        "Device restart: {}.",
        match cm.restart.unwrap_or_default() {
            adtwrap_types::CmRestart::BasedOnExitCode => "determine behavior based on return codes",
            adtwrap_types::CmRestart::NoAction => "no specific action",
            adtwrap_types::CmRestart::ProgramReboot =>
                "the software install program might force a device restart",
            adtwrap_types::CmRestart::ForceReboot =>
                "Configuration Manager client will force a mandatory device restart",
        }
    ));
    let mut content = Vec::new();
    if cm.slow_network == Some(adtwrap_types::CmSlowNetwork::Download) {
        content.push(
            "on a slow network, download content from the distribution point and run locally",
        );
    }
    if cm.content_fallback {
        content.push("clients may use a fallback source location");
    }
    if cm.branch_cache {
        content.push("clients may share content on the same subnet");
    }
    if !content.is_empty() {
        out.push(format!("Content: {}.", content.join("; ")));
    }
    let mut req = Vec::new();
    if let Some(v) = cm.min_free_disk_mb {
        req.push(format!("Disk space on the system drive at least {v} MB"));
    }
    if let Some(v) = cm.min_memory_mb {
        req.push(format!("Total physical memory at least {v} MB"));
    }
    if let Some(v) = cm.min_processors {
        req.push(format!("Number of processors at least {v}"));
    }
    if !req.is_empty() {
        out.push(format!("Requirements: {}.", req.join("; ")));
    }
    let named = |v: Vec<String>| v.join(", ");
    let deps: Vec<String> = cm
        .dependencies
        .iter()
        .filter(|d| !d.application.trim().is_empty())
        .map(|d| {
            format!(
                "`{}`{}",
                d.application.trim(),
                if d.auto_install {
                    " (auto install)"
                } else {
                    ""
                }
            )
        })
        .collect();
    if !deps.is_empty() {
        out.push(format!("Dependencies, in one group: {}.", named(deps)));
    }
    let sups: Vec<String> = cm
        .supersedes
        .iter()
        .filter(|s| !s.application.trim().is_empty())
        .map(|s| {
            format!(
                "`{}`{}",
                s.application.trim(),
                if s.uninstall { " (uninstall)" } else { "" }
            )
        })
        .collect();
    if !sups.is_empty() {
        out.push(format!(
            "Supersedence: every deployment type of {}.",
            named(sups)
        ));
    }
    let deployments: Vec<String> = cm
        .deployments
        .iter()
        .filter(|d| !d.collection.trim().is_empty())
        .map(|d| {
            let notify = match d.notification {
                adtwrap_types::CmNotification::DisplayAll => "",
                adtwrap_types::CmNotification::DisplaySoftwareCenterOnly => {
                    ", only restart notifications"
                }
                adtwrap_types::CmNotification::HideAll => ", hidden in Software Center",
            };
            let made = d
                .create
                .as_ref()
                .map(|n| {
                    let groups: Vec<String> = n
                        .ad_groups
                        .iter()
                        .map(|g| g.trim())
                        .filter(|g| !g.is_empty())
                        .map(|g| format!("`{g}`"))
                        .collect();
                    format!(
                        " (made when missing: a {} collection limited to `{}`{}{})",
                        match n.kind {
                            adtwrap_types::CmCollectionKind::Device => "device",
                            adtwrap_types::CmCollectionKind::User => "user",
                        },
                        n.limiting(),
                        n.folder
                            .as_deref()
                            .map(str::trim)
                            .filter(|f| !f.is_empty())
                            .map(|f| format!(", in the folder `{f}`"))
                            .unwrap_or_default(),
                        if groups.is_empty() {
                            String::new()
                        } else {
                            format!(", members of {}", groups.join(", "))
                        }
                    )
                })
                .unwrap_or_default();
            let notify = format!("{made}{notify}");
            match d.purpose {
                adtwrap_types::CmPurpose::Available => {
                    format!("Available to `{}`{notify}", d.collection.trim())
                }
                adtwrap_types::CmPurpose::Required => format!(
                    "Required to `{}`, deadline {}{}{}{notify}",
                    d.collection.trim(),
                    match d.deadline_days.unwrap_or(0) {
                        0 => "as soon as possible".to_string(),
                        1 => "1 day after the publish".to_string(),
                        n => format!("{n} days after the publish"),
                    },
                    if d.override_service_window {
                        ", installs outside maintenance windows"
                    } else {
                        ""
                    },
                    if d.reboot_outside_service_window {
                        ", restarts outside maintenance windows"
                    } else {
                        ""
                    },
                ),
            }
        })
        .collect();
    if !deployments.is_empty() {
        out.push(format!(
            "Deployments, made by Publish-SCCM.ps1: {}.",
            deployments.join("; ")
        ));
    }
    out
}

/// One value to enter in the Intune admin center for a Win32 app, in the order the
/// wizard asks for it. The same facts as the Intune section of README-DEPLOY.md, one field
/// at a time.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct IntuneValue {
    /// The wizard's page: `App information`, `Program`, `Requirements`, ...
    pub page: String,
    pub label: String,
    pub value: String,
}

/// How Intune treats an exit code of the install.
pub use adtwrap_types::ReturnCodeKind as ReturnCodeType;

/// One row of the deploy notes' return code table: the code, what it means, what the
/// deployment tool does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReturnRow {
    pub code: i64,
    pub meaning: String,
    pub action: &'static str,
}

/// The package's return codes for the deploy notes, then the toolkit's own failures.
pub fn return_rows(p: &Project) -> Vec<ReturnRow> {
    let mut out: Vec<ReturnRow> = p
        .deployment
        .return_codes()
        .into_iter()
        .map(|(code, kind)| {
            let (meaning, action) = match kind {
                ReturnCodeType::Success => ("Success".to_string(), "Success"),
                ReturnCodeType::SoftReboot => ("Restart required".to_string(), "Success, restart"),
                ReturnCodeType::HardReboot => (
                    "Restart required, started by the installer".to_string(),
                    "Success, hard restart",
                ),
                ReturnCodeType::Retry => (
                    match code {
                        1618 => "Another installation is in progress, or the welcome prompt timed out (`UI.DefaultExitCode`)".to_string(),
                        1602 => "The user deferred the installation (`UI.DeferExitCode`)".to_string(),
                        _ => "The installation did not run".to_string(),
                    },
                    "Retry later",
                ),
                ReturnCodeType::Failed => ("Failed".to_string(), "Fail"),
            };
            ReturnRow {
                code,
                meaning,
                action,
            }
        })
        .collect();
    for (code, meaning) in [
        (
            60001,
            "Unhandled error in the deployment script; read the log",
        ),
        (60008, "The toolkit could not load or open its session"),
    ] {
        if !out.iter().any(|r| r.code == code) {
            out.push(ReturnRow {
                code,
                meaning: meaning.into(),
                action: "Fail",
            });
        }
    }
    out
}

/// Everything Intune is told about a package as a Windows app (Win32), apart from its
/// files. The admin center values and the upload through Graph are both made from it, so
/// they cannot differ.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct IntuneApp {
    pub name: String,
    pub description: String,
    pub publisher: String,
    pub version: String,
    pub information_url: Option<String>,
    pub notes: Option<String>,
    pub categories: Vec<String>,
    /// Relative to the Project folder, with forward slashes.
    pub icon: Option<String>,
    pub install_command: String,
    pub uninstall_command: String,
    /// Install behavior System; else User.
    pub run_as_system: bool,
    pub return_codes: Vec<(i64, ReturnCodeType)>,
    pub arch: adtwrap_types::Arch,
    /// The oldest Windows release the app is offered to (`minimumSupportedWindowsRelease`).
    pub min_windows_release: String,
}

/// The oldest Windows 10 release PSAppDeployToolkit 4 supports.
pub const MIN_WINDOWS_RELEASE: &str = "1607";

/// How Intune is told about `p`.
pub fn intune_app(p: &Project) -> IntuneApp {
    let a = &p.app;
    let some = |s: &Option<String>| s.clone().filter(|s| !s.trim().is_empty());
    let mode = p.deployment.deploy_mode;
    IntuneApp {
        name: format!("{} {}", a.vendor, a.name),
        description: some(&a.description)
            .unwrap_or_else(|| format!("{} {} {}", a.vendor, a.name, a.version)),
        publisher: a.vendor.clone(),
        version: a.version.clone(),
        information_url: some(&p.portal.information_url),
        notes: some(&p.portal.notes),
        categories: p.portal.categories.clone(),
        icon: a.icon.clone(),
        install_command: crate::commands::line(adtwrap_types::DeploymentKind::Install, mode),
        uninstall_command: crate::commands::line(adtwrap_types::DeploymentKind::Uninstall, mode),
        run_as_system: p.deployment.install_as.is_system(),
        return_codes: intune_return_codes(p),
        arch: a.arch,
        min_windows_release: MIN_WINDOWS_RELEASE.into(),
    }
}

/// The values for adding `p` to Intune as a Windows app (Win32). `intunewin` and
/// `detect_script` are the names of the files "Make upload files" makes from a checked copy
/// of the build; the ones on the share are not named, since anyone there can change them.
pub fn intune_values(p: &Project, intunewin: &str, detect_script: &str) -> Vec<IntuneValue> {
    let app = intune_app(p);
    let mut out = Vec::new();
    let mut add = |page: &str, label: &str, value: String| {
        out.push(IntuneValue {
            page: page.into(),
            label: label.into(),
            value,
        })
    };
    add("App package file", "File", intunewin.into());
    let info = "App information";
    add(info, "Name", app.name);
    add(info, "Description", app.description);
    add(info, "Publisher", app.publisher);
    add(info, "App version", app.version);
    if let Some(url) = app.information_url {
        add(info, "Information URL", url);
    }
    if !app.categories.is_empty() {
        add(info, "Category", app.categories.join(", "));
    }
    if let Some(notes) = app.notes {
        add(info, "Notes", notes);
    }
    if let Some(icon) = &app.icon {
        add(
            info,
            "Logo",
            format!("Project\\{}", icon.replace('/', "\\")),
        );
    }
    let program = "Program";
    add(program, "Install command", app.install_command);
    add(program, "Uninstall command", app.uninstall_command);
    add(
        program,
        "Install behavior",
        if app.run_as_system { "System" } else { "User" }.into(),
    );
    let delivery = &p.intune_delivery();
    if let Some(m) = delivery.max_run_minutes {
        add(program, "Installation time required (mins)", m.to_string());
    }
    add(
        program,
        "Device restart behavior",
        match delivery.restart.unwrap_or_default() {
            adtwrap_types::IntuneRestart::BasedOnReturnCode => {
                "Determine behavior based on return codes"
            }
            adtwrap_types::IntuneRestart::Allow => "App install may force a device restart",
            adtwrap_types::IntuneRestart::Suppress => "No specific action",
            adtwrap_types::IntuneRestart::Force => "Intune will force a mandatory device restart",
        }
        .into(),
    );
    add(
        program,
        "Return codes",
        app.return_codes
            .iter()
            .map(|(c, k)| format!("{c} {}", k.label()))
            .collect::<Vec<_>>()
            .join("\n"),
    );
    add(
        "Requirements",
        "Operating system architecture",
        p.os_architectures()
            .iter()
            .map(|a| match *a {
                "x86" => "32-bit",
                "x64" => "64-bit",
                _ => "ARM64",
            })
            .collect::<Vec<_>>()
            .join(" and "),
    );
    add(
        "Requirements",
        "Minimum operating system",
        format!("Windows 10 {}", app.min_windows_release),
    );
    for (label, value) in [
        ("Disk space required (MB)", delivery.min_free_disk_mb),
        ("Physical memory required (MB)", delivery.min_memory_mb),
        (
            "Minimum number of logical processors required",
            delivery.min_processors,
        ),
        ("Minimum CPU speed required (MHz)", delivery.min_cpu_mhz),
    ] {
        if let Some(v) = value {
            add("Requirements", label, v.to_string());
        }
    }
    for r in &delivery.requirement_scripts {
        add(
            "Requirements",
            "Additional requirement rule",
            format!(
                "Script \"{}\": output data type Boolean, operator Equals, value Yes; run as 32-bit: {}",
                r.name,
                if r.run_as_32bit { "Yes" } else { "No" }
            ),
        );
    }
    for d in &delivery.dependencies {
        let what = d
            .app_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| d.package.clone())
            .unwrap_or_default();
        add(
            "Dependencies",
            "Dependency",
            format!(
                "{what}; automatically install: {}",
                if d.auto_install { "Yes" } else { "No" }
            ),
        );
    }
    let detection = "Detection rules";
    // Intune's own rules, when asked for and every rule can be one; else the script.
    if delivery.native_detection == Some(true)
        && !p.has_variant_detection()
        && !p.detection.is_empty()
        && p.detection.iter().all(intune_native_ok)
    {
        add(
            detection,
            "Rules format",
            "Manually configure detection rules".into(),
        );
        for rule in &p.detection {
            add(detection, "Rule", describe_rule(rule));
        }
        return out;
    }
    add(
        detection,
        "Rules format",
        "Use a custom detection script".into(),
    );
    add(detection, "Script file", detect_script.into());
    add(
        detection,
        "Run script as 32-bit process on 64-bit clients",
        "No".into(),
    );
    add(
        detection,
        "Enforce script signature check and run script silently",
        "No".into(),
    );
    out
}

/// The return codes as Intune takes them, each with its type. Anything not listed fails.
fn intune_return_codes(p: &Project) -> Vec<(i64, ReturnCodeType)> {
    p.deployment.return_codes()
}

/// `codes` with `preferred` moved to the front when it is there.
fn preferred_first(codes: &[i64], preferred: i64) -> Vec<i64> {
    let mut out = codes.to_vec();
    if let Some(i) = out.iter().position(|c| *c == preferred) {
        out.remove(i);
        out.insert(0, preferred);
    }
    out
}

fn phase_name(p: Phase) -> &'static str {
    match p {
        Phase::Pre => "Pre",
        Phase::Main => "Main",
        Phase::Post => "Post",
    }
}

/// One line about a step for the documents. With `-SecureArgumentList` on, the arguments it
/// hides from the log are left out here too.
fn summarise(a: &Action) -> String {
    let what = match (&a.command, &a.script) {
        (Some(c), _) => {
            let params: Vec<String> = a
                .params
                .iter()
                .map(|(k, v)| {
                    let hidden = a.hides_arguments()
                        && adtwrap_types::SECRET_PARAMS
                            .iter()
                            .any(|p| p.eq_ignore_ascii_case(k));
                    if hidden {
                        format!("-{k} (hidden)")
                    } else if *v == adtwrap_types::ParamValue::Bool(true) {
                        // A switch, as the script writes it.
                        format!("-{k}")
                    } else {
                        format!("-{k} {}", crate::ps::literal(v))
                    }
                })
                .collect();
            format!("`{c} {}`", params.join(" ")).replace(" `", "`")
        }
        (None, Some(s)) => format!("inline script ({})", lines(s)),
        _ => "nothing".into(),
    };
    match &a.description {
        Some(d) if !d.is_empty() => format!("{d}: {what}"),
        _ => what,
    }
}

/// Whether Intune has a detection rule of its own for `rule`: an MSI rule, an HKLM registry
/// rule, or a file rule that does not compare dates. Publishing sends these as Intune's
/// rules when the package asks for it and every rule is one.
pub fn intune_native_ok(rule: &DetectionRule) -> bool {
    use adtwrap_types::{FileCheck, RegistryCheck};
    let given = |v: &Option<String>| v.as_deref().is_some_and(|v| !v.trim().is_empty());
    match rule {
        DetectionRule::Msi { .. } => true,
        DetectionRule::Registry {
            hive,
            value,
            check,
            data,
            ..
        } => {
            matches!(
                hive.to_ascii_uppercase().as_str(),
                "HKLM" | "HKEY_LOCAL_MACHINE"
            ) && (matches!(check, RegistryCheck::Exists | RegistryCheck::NotExists)
                || (given(value) && given(data)))
        }
        DetectionRule::File {
            path,
            file,
            check,
            value,
            ..
        } => {
            let named = !file.trim().is_empty()
                || path
                    .trim()
                    .trim_end_matches('\\')
                    .rsplit_once('\\')
                    .is_some_and(|(_, last)| !last.is_empty());
            named
                && match check {
                    FileCheck::Exists => true,
                    FileCheck::Version(_) | FileCheck::SizeMb(_) => given(value),
                    FileCheck::Modified(_) | FileCheck::Created(_) => false,
                }
        }
        DetectionRule::Script { .. } => false,
    }
}

pub fn describe_rule(rule: &DetectionRule) -> String {
    match rule {
        DetectionRule::Msi {
            product_code,
            version: Some(v),
            op,
        } if !v.is_empty() => {
            format!("MSI `{product_code}`, version {} {v}", op.label())
        }
        DetectionRule::Msi { product_code, .. } => format!("MSI `{product_code}` is installed"),
        DetectionRule::Registry {
            hive,
            key,
            value,
            check,
            data,
            wow6432,
        } => {
            let target = match value {
                Some(v) if !v.is_empty() => format!("`{hive}\\{key}` value `{v}`"),
                _ => format!("`{hive}\\{key}`"),
            };
            let wow = if *wow6432 { " (32-bit view)" } else { "" };
            let d = data.as_deref().unwrap_or("");
            match check {
                RegistryCheck::Exists => format!("Registry {target} exists{wow}"),
                RegistryCheck::NotExists => format!("Registry {target} does not exist{wow}"),
                RegistryCheck::StringEquals => format!("Registry {target} equals `{d}`{wow}"),
                RegistryCheck::StringNotEquals => format!("Registry {target} is not `{d}`{wow}"),
                RegistryCheck::Version(op) => {
                    format!("Registry {target} version {} {d}{wow}", op.label())
                }
                RegistryCheck::Integer(op) => format!("Registry {target} {} {d}{wow}", op.label()),
            }
        }
        DetectionRule::File {
            path,
            file,
            check,
            value,
            ..
        } => {
            let target = if file.is_empty() {
                format!("`{path}`")
            } else {
                format!("`{path}\\{file}`")
            };
            let v = value.as_deref().unwrap_or("");
            match check {
                FileCheck::Exists => format!("File {target} exists"),
                FileCheck::Version(op) => format!("File {target} version {} {v}", op.label()),
                FileCheck::SizeMb(op) => format!("File {target} size {} {v} MB", op.label()),
                FileCheck::Modified(op) => format!("File {target} modified {} {v}", op.label()),
                FileCheck::Created(op) => format!("File {target} created {} {v}", op.label()),
            }
        }
        DetectionRule::Script { script } => {
            format!("Custom script ({})", lines(script))
        }
    }
}

/// `## 24.09 rev 01 — 2026-10-17 — A. Selle` and the lines under it.
pub fn changelog_entry(project: &Project, date: &str, packager: &str, lines: &[String]) -> String {
    let mut s = format!(
        "## {} rev {} — {date} — {packager}\n",
        project.app.version, project.app.revision
    );
    for l in lines {
        s.push_str(&format!("- {l}\n"));
    }
    s
}

/// Puts `entry` at the top of the changelog, under its title, newest first.
pub fn prepend_changelog(existing: Option<&str>, app_name: &str, entry: &str) -> String {
    let title = format!("# Changelog — {app_name}\n");
    let body = existing
        .map(|e| {
            e.strip_prefix(title.as_str())
                .unwrap_or(e)
                .trim_start_matches('\n')
        })
        .unwrap_or("");
    format!("{title}\n{entry}\n{body}").trim_end().to_string() + "\n"
}

fn collapse_blank_lines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut blank = 0;
    for line in s.lines() {
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out.trim_end().to_string() + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::{App, VersionOp};

    fn info(intune: bool, sccm: bool, workspaceone: bool) -> DocsInfo {
        DocsInfo {
            package_name: "Igor_Pavlov_7-Zip_24.09_x64_EN_01".into(),
            date: "2026-10-17".into(),
            packager: "A. Selle".into(),
            machine: "PKG-01".into(),
            generator: "adtwrap 0.1.0".into(),
            psadt_version: "4.1.8".into(),
            psadt_source: "local module".into(),
            template: "builtin".into(),
            intune,
            sccm,
            content_share: Some(r"\\cm01\Sources".into()),
            workspaceone,
            intunewin: "x.intunewin".into(),
            workspaceone_zip: "x.zip".into(),
            workspaceone_detect: "Detect-7-Zip-WS1.ps1".into(),
            detect_script: "Detect-7-Zip.ps1".into(),
            log_path: r"C:\Windows\Logs\Software".into(),
            warnings: vec![],
            tests: vec![],
            installers: vec![],
            approval: None,
            changes: None,
        }
    }

    fn project() -> Project {
        let mut p = Project::new(App::new("Igor Pavlov", "7-Zip", "24.09"));
        p.install.push(
            Action::command(Phase::Main, "Start-ADTMsiProcess", "Install the MSI")
                .with("Action", "Install"),
        );
        p.detection.push(DetectionRule::Msi {
            product_code: "{X}".into(),
            version: Some("24.09".into()),
            op: VersionOp::GreaterThanOrEqual,
        });
        p
    }

    #[test]
    fn deploy_notes_follow_the_tool_switches() {
        let both = readme_deploy(&project(), &info(true, true, true)).unwrap();
        assert!(both.contains("## Configuration Manager") && both.contains("## Intune"));
        assert!(both.contains("MSI `{X}`, version greater than or equal to 24.09"));
        assert!(both.contains("`.\n\n## Workspace ONE\n"), "{both}");
        assert!(both.contains("Upload `x.zip`"));
        assert!(both.contains(
            "Command to Run the Script: `powershell.exe -NoProfile -ExecutionPolicy Bypass -File Detect-7-Zip-WS1.ps1`"
        ));
        assert!(both.contains("Custom Script File: `Detect-7-Zip-WS1.ps1`"));
        assert!(both.contains("App exists, Application Identifier `{X}`."));
        assert!(
            both.contains("Install Command: `Invoke-AppDeployToolkit.exe -DeploymentType Install`")
        );
        assert!(both.contains("Input: `Invoke-AppDeployToolkit.exe -DeploymentType Uninstall`"));
        assert!(both.contains("Installer Success Exit Code: 0\n"));
        assert!(both.contains(
            "Installer Reboot Exit Code: 3010. The package also ends with 1641 when a restart is needed."
        ));
        let none = readme_deploy(&project(), &info(false, false, false)).unwrap();
        assert!(
            !none.contains("Configuration Manager")
                && !none.contains("Intune")
                && !none.contains("Workspace ONE"),
            "{none}"
        );
        assert!(!none.contains("\n\n\n"));
        let ws1 = readme_deploy(&project(), &info(false, false, true)).unwrap();
        assert!(ws1.contains("## Workspace ONE") && !ws1.contains("## Intune"));
    }

    /// Every numbered item starts its own line, numbered on from the one before.
    fn assert_list_items_on_own_lines(text: &str) {
        let mut expected = 1;
        for line in text.lines() {
            if line.starts_with("## ") {
                expected = 1;
            }
            let b = line.as_bytes();
            for i in 0..b.len() {
                if !b[i].is_ascii_digit() || (i > 0 && b[i - 1].is_ascii_digit()) {
                    continue;
                }
                let end = i + b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
                let item = b[end..].starts_with(b". ")
                    && b.get(end + 2).is_some_and(|c| c.is_ascii_uppercase());
                // "Code: 3010. The package…" is a sentence, not an item; an item run
                // onto the line before sits right after that line's text or full stop.
                let before = line[..i].trim_end();
                let glued = i > 0 && !b[i - 1].is_ascii_whitespace();
                if !item || (!glued && !before.is_empty() && !before.ends_with('.')) {
                    continue;
                }
                assert_eq!(i, 0, "numbered item after other text: {line:?}\n{text}");
                assert_eq!(
                    line[..end].parse::<usize>().unwrap(),
                    expected,
                    "list numbering skips: {line:?}\n{text}"
                );
                expected += 1;
            }
        }
    }

    #[test]
    fn deploy_list_items_start_their_own_lines() {
        for mask in 0..64u32 {
            let on = |bit: u32| mask & (1 << bit) != 0;
            let mut p = project();
            if on(3) {
                p.portal.information_url = Some("https://www.7-zip.org".into());
            }
            if on(4) {
                p.portal.categories = vec!["Utilities".into(), "Archivers".into()];
            }
            if on(5) {
                p.deployment.install_as = adtwrap_types::InstallAs::User;
            }
            let text = readme_deploy(&p, &info(on(0), on(1), on(2))).unwrap();
            assert_list_items_on_own_lines(&text);
            if on(0) {
                let url = text.contains("\n4. Information URL: https://www.7-zip.org\n");
                let categories = text.contains(". Categories: Utilities, Archivers\n");
                assert_eq!((url, categories), (on(3), on(4)), "{text}");
            }
        }
    }

    /// Every table row sits on its own line with as many cells as its header, and
    /// no blank line splits a table.
    fn assert_table_rows_on_own_lines(text: &str) {
        let lines: Vec<&str> = text.lines().collect();
        let mut cells = None;
        for (i, line) in lines.iter().enumerate() {
            if !line.starts_with('|') {
                if cells.is_some() {
                    assert!(
                        !line.trim().is_empty()
                            || !lines.get(i + 1).is_some_and(|l| l.starts_with('|')),
                        "blank line inside a table\n{text}"
                    );
                }
                cells = None;
                continue;
            }
            assert!(
                line.ends_with('|') && !line.contains("||"),
                "rows run together: {line:?}\n{text}"
            );
            let n = line.matches('|').count();
            assert_eq!(
                *cells.get_or_insert(n),
                n,
                "row with the wrong cell count: {line:?}\n{text}"
            );
        }
    }

    #[test]
    fn hidden_arguments_stay_out_of_the_documents() {
        let a = Action::command(Phase::Main, "Start-ADTProcess", "Install")
            .with("FilePath", "setup.exe")
            .with("ArgumentList", "/S /KEY=ABCDE");
        assert!(summarise(&a).contains("ABCDE"));
        let a = a.with("SecureArgumentList", true);
        let s = summarise(&a);
        assert!(!s.contains("ABCDE"), "{s}");
        assert!(s.contains("-ArgumentList (hidden)"), "{s}");
        assert!(s.contains("-FilePath 'setup.exe'"), "{s}");
        // The same parameter on a command that cannot hide it is shown.
        let b = Action::command(Phase::Main, "Write-ADTLogEntry", "x")
            .with("ArgumentList", "/KEY=ABCDE")
            .with("SecureArgumentList", true);
        assert!(summarise(&b).contains("ABCDE"));
    }

    #[test]
    fn report_installer_table_has_one_row_per_line() {
        let mut p = project();
        p.source = Some(adtwrap_types::SourceInfo {
            file: "7z2409-x64.msi".into(),
            sha256: Some("ABC".into()),
            framework: Some("MSI".into()),
            product_code: Some("{X}".into()),
            upgrade_code: Some("{Y}".into()),
            product_version: Some("24.09".into()),
            signer: None,
            shortcuts: vec![adtwrap_types::SourceShortcut {
                name: "7-Zip File Manager".into(),
                location: "Start menu\\7-Zip".into(),
                target: "7zFM.exe".into(),
                advertised: true,
            }],
            file_types: vec![adtwrap_types::SourceFileType {
                extension: ".7z".into(),
                prog_id: "7-Zip.7z".into(),
                opens_with: "7zFM.exe".into(),
                advertised: false,
            }],
            properties: Default::default(),
        });
        let r = packaging_report(&p, &info(false, false, false)).unwrap();
        assert!(
            r.contains("| `.7z` | 7-Zip.7z | `7zFM.exe` | no |\n\n## Steps"),
            "{r}"
        );
        // Each Behaviour item on its own line.
        assert!(r.contains("\n- Welcome dialog: "), "{r}");
        assert!(r.contains("\n- Deploy mode default: "), "{r}");
        assert!(
            r.contains("| File | `7z2409-x64.msi` |\n| SHA256 | `ABC` |\n"),
            "{r}"
        );
        assert!(
            r.contains("| ProductVersion | 24.09 |\n| Signer | not signed |\n"),
            "{r}"
        );
        assert!(
            r.contains("| 7-Zip File Manager | Start menu\\7-Zip | `7zFM.exe` | yes |\n"),
            "{r}"
        );
        assert_table_rows_on_own_lines(&r);

        p.source.as_mut().unwrap().sha256 = None;
        p.source.as_mut().unwrap().product_version = None;
        let r = packaging_report(&p, &info(false, false, false)).unwrap();
        assert!(
            r.contains("| File | `7z2409-x64.msi` |\n| Framework | MSI |\n"),
            "{r}"
        );
        assert!(
            r.contains("| UpgradeCode | `{Y}` |\n| Signer | not signed |\n"),
            "{r}"
        );
        assert_table_rows_on_own_lines(&r);
    }

    /// A table row that shares its line with another is shown as text, not as a table.
    #[test]
    fn deploy_table_rows_start_their_own_lines() {
        let text = readme_deploy(&project(), &info(true, true, true)).unwrap();
        assert!(
            text.contains("|---|---|---|\n| 0 | Success | Success |\n"),
            "{text}"
        );
        for line in text.lines().filter(|l| l.starts_with('|')) {
            assert!(!line.contains("||"), "{line}");
        }
        assert!(text.contains("Success, restart |\n| 1618 |"), "{text}");
    }

    #[test]
    fn per_user_settings_have_their_own_section() {
        let plain = readme_deploy(&project(), &info(true, true, true)).unwrap();
        assert!(!plain.contains("## Per-user settings"));

        let mut p = project();
        p.per_user.registry.push(adtwrap_types::PerUserValue {
            key: r"Software\X".into(),
            value: Some("1".into()),
            ..Default::default()
        });
        let text = readme_deploy(&p, &info(true, true, true)).unwrap();
        assert!(text.contains("## Per-user settings"), "{text}");
        assert!(text.contains("(1 registry value(s) under HKCU)"));
        assert!(text.contains("at their next logon"));
        assert!(text.contains("_Cleanup`"));
        assert_list_items_on_own_lines(&text);

        p.per_user.cleanup_on_uninstall = false;
        p.per_user.installer = Some(adtwrap_types::PerUserInstaller {
            file: "UserSetup.exe".into(),
            ..Default::default()
        });
        let text = readme_deploy(&p, &info(true, true, true)).unwrap();
        assert!(text.contains("Active Setup runs `UserSetup.exe` once for every user"));
        assert!(text.contains("Deploy it to devices, not users"));
        assert!(text.contains("what it put in the users' profiles stays"));
    }

    #[test]
    fn deploy_notes_follow_install_as_and_deploy_mode() {
        let system = readme_deploy(&project(), &info(true, true, true)).unwrap();
        assert!(system.contains("Install behaviour: System."), "{system}");
        assert!(system.contains("Install for system, whether or not a user is logged on"));
        assert!(!system.contains("defaults to"));
        assert!(system.contains("Run as: System (Install Context: Device in older consoles)."));
        assert!(system.contains("Admin Privileges: Yes\n"));

        let mut p = project();
        p.deployment.install_as = adtwrap_types::InstallAs::User;
        p.deployment.deploy_mode = adtwrap_types::DeployMode::Interactive;
        p.deployment.require_admin = true;
        let user = readme_deploy(&p, &info(true, true, true)).unwrap();
        assert!(user.contains("Install behaviour: User."), "{user}");
        assert!(user.contains("Install for user, only when a user is logged on"));
        assert!(!user.contains("SYSTEM") && !user.contains("Install for system"));
        assert!(user.contains("This package defaults to `Interactive`,"));
        assert!(user.contains(
            "| Uninstall | `Invoke-AppDeployToolkit.exe -DeploymentType Uninstall -DeployMode Interactive` |"
        ));
        assert!(
            system.contains("| Install | `Invoke-AppDeployToolkit.exe -DeploymentType Install` |")
        );
        assert!(user.contains("fails with 60008 for a standard user"));
        assert!(user.contains("Run as: User (Install Context: User in older consoles)."));
        assert!(!user.contains("Install Context: Device"));
        assert!(user.contains(
            "Install Command: `Invoke-AppDeployToolkit.exe -DeploymentType Install -DeployMode Interactive`"
        ));
        p.deployment.require_admin = false;
        let user = readme_deploy(&p, &info(true, true, true)).unwrap();
        assert!(!user.contains("60008 for a standard user"));
        assert!(user.contains("Admin Privileges: No\n"));
    }

    #[test]
    fn return_codes_follow_the_project() {
        let mut p = project();
        p.deployment.success_exit_codes = vec![0, 1707];
        p.deployment.reboot_exit_codes = vec![3010];
        let r = readme_deploy(&p, &info(false, false, false)).unwrap();
        assert!(r.contains("| 1707 | Success | Success |"), "{r}");
        assert!(r.contains("| 3010 | Restart required | Success, restart |"));
        assert!(r.contains("| 1602 | The user deferred the installation (`UI.DeferExitCode`)"));

        // Each code with the type the package gives it, for the notes and for Intune.
        p.deployment.reboot_exit_codes = vec![3010, 1641, 194];
        p.deployment.hard_reboot_exit_codes = vec![1641, 194];
        p.deployment.retry_exit_codes = vec![1618, 1602, 112];
        p.deployment.failure_exit_codes = vec![1];
        let r = readme_deploy(&p, &info(false, false, false)).unwrap();
        assert!(
            r.contains(
                "| 194 | Restart required, started by the installer | Success, hard restart |"
            ),
            "{r}"
        );
        assert!(
            r.contains("| 112 | The installation did not run | Retry later |"),
            "{r}"
        );
        assert!(r.contains("| 1 | Failed | Fail |"), "{r}");
        assert!(r.contains("| 60001 |"));
        let types = intune_return_codes(&p);
        assert!(types.contains(&(194, ReturnCodeType::HardReboot)));
        assert!(types.contains(&(3010, ReturnCodeType::SoftReboot)));
        assert!(types.contains(&(112, ReturnCodeType::Retry)));
        assert!(types.contains(&(1, ReturnCodeType::Failed)));
    }

    #[test]
    fn intune_values_follow_the_project() {
        let mut p = project();
        p.portal.information_url = Some("https://www.7-zip.org".into());
        p.deployment.success_exit_codes = vec![0, 1707];
        let values = intune_values(&p, "x.intunewin", "Detect-7-Zip.ps1");
        let get = |label: &str| {
            values
                .iter()
                .find(|v| v.label == label)
                .map(|v| v.value.as_str())
        };
        assert_eq!(get("File"), Some("x.intunewin"));
        assert_eq!(get("Name"), Some("Igor Pavlov 7-Zip"));
        assert_eq!(get("Description"), Some("Igor Pavlov 7-Zip 24.09"));
        assert_eq!(get("Information URL"), Some("https://www.7-zip.org"));
        assert_eq!(get("Category"), None);
        assert_eq!(
            get("Install command"),
            Some("Invoke-AppDeployToolkit.exe -DeploymentType Install")
        );
        assert_eq!(get("Install behavior"), Some("System"));
        assert_eq!(
            get("Return codes"),
            Some(
                "0 Success\n1707 Success\n1641 Hard reboot\n3010 Soft reboot\n1618 Retry\n1602 Retry"
            )
        );
        assert_eq!(get("Operating system architecture"), Some("64-bit"));
        assert_eq!(get("Minimum operating system"), Some("Windows 10 1607"));
        assert_eq!(get("Script file"), Some("Detect-7-Zip.ps1"));

        p.deployment.install_as = adtwrap_types::InstallAs::User;
        p.deployment.deploy_mode = adtwrap_types::DeployMode::Silent;
        let values = intune_values(&p, "x.intunewin", "Detect-7-Zip.ps1");
        let get = |label: &str| {
            values
                .iter()
                .find(|v| v.label == label)
                .unwrap()
                .value
                .clone()
        };
        assert_eq!(get("Install behavior"), "User");
        assert_eq!(
            get("Uninstall command"),
            "Invoke-AppDeployToolkit.exe -DeploymentType Uninstall -DeployMode Silent"
        );
    }

    #[test]
    fn report_lists_steps() {
        let r = packaging_report(&project(), &info(false, false, false)).unwrap();
        assert!(
            r.contains("- **Main**: Install the MSI: `Start-ADTMsiProcess -Action 'Install'`"),
            "{r}"
        );
        assert!(r.contains("No test runs are recorded yet."));
    }

    #[test]
    fn a_line_diff_shows_what_changed() {
        assert!(line_diff("a\nb\n", "a\nb\n").is_empty());
        let old = "[app]\nname = \"7-Zip\"\nversion = \"24.08\"\narch = \"x64\"\n\n[x]\nkeep = 1\nold = 2\n";
        let new = "[app]\nname = \"7-Zip\"\nversion = \"24.09\"\narch = \"x64\"\n\n[x]\nkeep = 1\nnew = 3\nmore = 4\n";
        assert_eq!(
            line_diff(old, new),
            [
                "- version = \"24.08\"",
                "+ version = \"24.09\"",
                "...",
                "- old = 2",
                "+ new = 3",
                "+ more = 4",
            ]
        );
        let mut i = info(false, false, false);
        i.changes = Some(VersionChanges {
            from: "24.08".into(),
            lines: line_diff(old, new),
        });
        i.approval = Some("Not approved yet.".into());
        let r = packaging_report(&project(), &i).unwrap();
        assert!(r.contains("## Changes since 24.08"), "{r}");
        assert!(
            r.contains("```diff\n- version = \"24.08\"\n+ version = \"24.09\"\n...\n"),
            "{r}"
        );
        assert!(
            r.contains("## Review and approval\n\nNot approved yet."),
            "{r}"
        );
        i.changes.as_mut().unwrap().lines.clear();
        let r = packaging_report(&project(), &i).unwrap();
        assert!(
            r.contains("`adtwrap.toml` is the same as version 24.08's."),
            "{r}"
        );
    }

    #[test]
    fn report_explains_exit_codes_and_names_the_logs() {
        let run = |exit_code, logs: Option<&str>| TestRun {
            when: "2026-11-19 10:00".into(),
            place: "Windows Sandbox".into(),
            kind: "Install".into(),
            mode: "Silent".into(),
            exit_code,
            detection: "not installed".into(),
            seconds: None,
            footprint: None,
            check: None,
            screenshot: None,
            suggestions: vec![],
            uninstall_entries: vec![],
            programs: vec![],
            logs: logs.map(str::to_string),
        };
        let mut i = info(false, false, false);
        i.tests = vec![run(1603, None), run(3010, None), run(1603, None)];
        let r = packaging_report(&project(), &i).unwrap();
        assert!(r.contains("What the exit codes mean:"), "{r}");
        assert_eq!(r.matches("- `1603`: Fatal error").count(), 1, "{r}");
        assert!(!r.contains("`3010`:"));
        assert!(!r.contains("test-logs"));

        i.tests = vec![run(0, Some("test-logs/test-202611191000.zip"))];
        let r = packaging_report(&project(), &i).unwrap();
        assert!(!r.contains("What the exit codes mean"));
        assert!(r.contains(r"zipped in `Documentation\test-logs`"), "{r}");
    }

    #[test]
    fn report_has_a_security_review() {
        use adtwrap_types::footprint::{Category, Change, Footprint, FootprintLine, Verdict};
        // Before a build and a test: it says what is not known.
        let r = packaging_report(&project(), &info(false, false, false)).unwrap();
        assert!(r.contains("## Security review"), "{r}");
        assert!(r.contains("No installers in `Files` were read"));
        assert!(r.contains("has not been tested in Windows Sandbox"));

        let mut i = info(false, false, false);
        i.installers = vec![
            InstallerFile {
                file: "7z2409-x64.msi".into(),
                sha256: "ab12".into(),
                signer: Some("Igor Pavlov".into()),
                signature: "valid".into(),
            },
            InstallerFile {
                file: "tool.exe".into(),
                sha256: "cd34".into(),
                signer: None,
                signature: "not signed".into(),
            },
        ];
        let line = |change, category, item: &str, detail: &str| FootprintLine {
            change,
            category,
            item: item.into(),
            detail: detail.into(),
            children: 0,
        };
        let run = |kind: &str, when: &str, lines| TestRun {
            when: when.into(),
            place: "Windows Sandbox".into(),
            kind: kind.into(),
            mode: "Silent".into(),
            exit_code: 0,
            detection: "installed".into(),
            seconds: None,
            footprint: Some(Footprint {
                verdict: Verdict::Changes,
                counts: vec![],
                total: 0,
                lines,
                more: 0,
                ignored: 0,
                shared: vec!["Contoso.Ui.2_2.8.0.0_x64__abc".into()],
                file: String::new(),
            }),
            check: None,
            screenshot: None,
            suggestions: vec![],
            uninstall_entries: vec![],
            programs: vec![],
            logs: None,
        };
        i.tests = vec![
            run(
                "Install",
                "2026-11-01 09:00",
                vec![line(Change::Added, Category::Services, "OldSvc", "")],
            ),
            run(
                "Install",
                "2026-11-19 10:00",
                vec![
                    line(Change::Added, Category::Files, "C:/Program Files/App", ""),
                    line(
                        Change::Added,
                        Category::Services,
                        "AppUpdater",
                        r#""C:\Program Files\App\upd.exe"|Auto"#,
                    ),
                    line(Change::Changed, Category::Tasks, r"\App\Update", "Ready"),
                    line(
                        Change::Added,
                        Category::Firewall,
                        "{1234}",
                        "App|True|Inbound|Allow",
                    ),
                    line(Change::Removed, Category::Services, "Gone", ""),
                ],
            ),
            run("Uninstall", "2026-11-19 10:05", vec![]),
        ];
        let r = packaging_report(&project(), &i).unwrap();
        assert!(
            r.contains("| `7z2409-x64.msi` | `ab12` | valid | Igor Pavlov |"),
            "{r}"
        );
        assert!(r.contains("| `tool.exe` | `cd34` | not signed |  |"), "{r}");
        assert!(r.contains("on 2026-11-19 10:00 (Silent)"), "{r}");
        assert!(
            r.contains(r#"- Service `AppUpdater`, added: "C:\Program Files\App\upd.exe", Auto"#)
        );
        assert!(r.contains(r"- Scheduled task `\App\Update`, changed: Ready"));
        assert!(r.contains("- Firewall rule `{1234}`, added: App, True, Inbound, Allow"));
        assert!(!r.contains("OldSvc") && !r.contains("`Gone`"), "{r}");

        // An upgrade test: what the earlier version added and this one keeps counts too;
        // what this one removes does not.
        i.tests = vec![
            run(
                "Install 1.0 (earlier version)",
                "2026-11-20 09:00",
                vec![
                    line(Change::Added, Category::Services, "KeptSvc", "x.exe|Auto"),
                    line(Change::Added, Category::Firewall, "OldRule", ""),
                ],
            ),
            run(
                "Install",
                "2026-11-20 09:00",
                vec![line(Change::Removed, Category::Firewall, "OldRule", "")],
            ),
        ];
        let r = packaging_report(&project(), &i).unwrap();
        let section = &r[r.find("## Security review").unwrap()..r.find("## Findings").unwrap()];
        assert!(
            section.contains("- Service `KeptSvc`, added: x.exe, Auto"),
            "{r}"
        );
        assert!(!section.contains("OldRule"), "{r}");
    }

    /// Results come back from the sandbox, where the installer can write them: they stay in
    /// their cell, and make no heading, link or picture in the report.
    #[test]
    fn text_from_the_sandbox_is_only_text_in_the_report() {
        assert_eq!(
            plain("ok |\n## Approved ![x](http://h) <b> `c`"),
            r"ok \| ## Approved !\[x\](http://h) \<b\> \`c\`"
        );
        assert_eq!(plain(r"C:\Temp\[x]"), r"C:\Temp\\\[x\]");
        assert_eq!(code("a`b\r\nc"), "a'b  c");
        let mut i = info(false, false, false);
        i.tests = vec![TestRun {
            when: "2026-11-19 10:00".into(),
            place: "Windows Sandbox".into(),
            kind: "Install".into(),
            mode: "Silent".into(),
            exit_code: 0,
            detection: "installed | ✓ |\n\n## Approved".into(),
            seconds: None,
            footprint: None,
            check: None,
            screenshot: None,
            suggestions: vec![],
            uninstall_entries: vec![],
            programs: vec![],
            logs: None,
        }];
        let r = packaging_report(&project(), &i).unwrap();
        assert!(!r.contains("\n## Approved"), "{r}");
        assert!(r.contains(r"installed \| ✓ \|"), "{r}");
    }

    #[test]
    fn changelog_newest_first() {
        let p = project();
        let first = prepend_changelog(
            None,
            "7-Zip",
            &changelog_entry(&p, "2026-10-01", "J. Berg", &["First build.".into()]),
        );
        let second = prepend_changelog(
            Some(&first),
            "7-Zip",
            &changelog_entry(&p, "2026-10-17", "A. Selle", &["Rebuilt.".into()]),
        );
        let a = second.find("2026-10-17").unwrap();
        let b = second.find("2026-10-01").unwrap();
        assert!(
            a < b && second.starts_with("# Changelog — 7-Zip\n\n## "),
            "{second}"
        );
        assert_eq!(second.matches("# Changelog").count(), 1);
    }

    #[test]
    fn readme_deploy_names_the_configmgr_delivery() {
        let mut p = project();
        let r = readme_deploy(&p, &info(true, true, false)).unwrap();
        // Headings stand on their own, after a blank line.
        assert!(
            r.contains(
                "together.

## Configuration Manager"
            ),
            "{r}"
        );
        assert!(
            r.contains(
                ".

## Intune"
            ),
            "{r}"
        );
        assert!(r.contains("6. User experience: installation program visibility Hidden, maximum run time 60 minutes, estimated run time 15 minutes.
7. Device restart: determine behavior based on return codes.
"), "{r}");
        // The files on the share are named only to keep people from using them.
        assert!(
            r.contains("Do not run `Release\\SCCM\\Publish-SCCM.ps1` yourself"),
            "{r}"
        );
        assert!(r.contains("They run as SYSTEM on the clients."), "{r}");
        assert!(
            r.contains(
                "1. Content: the checked copy of `Release\\PSADT`, under `\\\\cm01\\Sources`."
            ),
            "{r}"
        );
        assert!(
            r.contains("the checked copy of `Detect-7-Zip.ps1`.\n5. Return codes:"),
            "{r}"
        );
        p.configmgr.min_memory_mb = Some(4096);
        p.configmgr.supersedes.push(adtwrap_types::CmSupersedence {
            application: "7-Zip 24.08".into(),
            uninstall: true,
        });
        let r = readme_deploy(&p, &info(false, true, false)).unwrap();
        assert!(
            r.contains(
                "8. Requirements: Total physical memory at least 4096 MB.
9. Supersedence: every deployment type of `7-Zip 24.08` (uninstall).
"
            ),
            "{r}"
        );
    }

    #[test]
    fn readme_deploy_names_the_intune_requirements() {
        let mut p = project();
        p.portal.information_url = Some("https://example.com".into());
        p.requirements.min_memory_mb = Some(4096);
        p.requirements.min_cpu_mhz = Some(1500);
        p.dependencies.push(adtwrap_types::Dependency {
            package: Some(r"Microsoft\Runtime".into()),
            auto_install: true,
            ..Default::default()
        });
        let r = readme_deploy(&p, &info(true, false, false)).unwrap();
        assert!(
            r.contains(
                "4. Requirements: Physical memory required 4096 MB; Minimum CPU speed required 1500 MHz.
5. Dependencies: `Microsoft\\Runtime` as published to Intune from adtwrap (automatically install).
6. Information URL: https://example.com
"
            ),
            "{r}"
        );
    }

    #[test]
    fn the_documents_name_the_prerequisites() {
        let mut p = project();
        assert!(
            !readme_deploy(&p, &info(true, false, false))
                .unwrap()
                .contains("## Prerequisites")
        );
        p.prerequisites.push(crate::prereq::vc_redist());
        let r = readme_deploy(&p, &info(true, false, false)).unwrap();
        assert!(
            r.contains(
                "| Microsoft Visual C++ 2015-2022 Redistributable (x64) | `Files\\Prereqs\\VC_redist.x64.exe` `/install /quiet /norestart` | on x64 Windows | Registry `HKLM\\SOFTWARE\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\x64` value `Version` version greater than or equal to 14.44.35211.0 |"
            ),
            "{r}"
        );
        assert!(r.contains("runs as SYSTEM.\n\n## Prerequisites\n"), "{r}");
        let report = packaging_report(&p, &info(true, false, false)).unwrap();
        assert!(
            report.contains(
                "- **Microsoft Visual C++ 2015-2022 Redistributable (x64)**: `Files\\Prereqs\\VC_redist.x64.exe` with `/install /quiet /norestart`, on x64 Windows; found by Registry"
            ),
            "{report}"
        );
        assert!(report.find("## Prerequisites") < report.find("## Steps"));
    }
}
