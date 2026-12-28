//! Publishing to Configuration Manager: `Release\SCCM\Publish-SCCM.ps1`.
//!
//! The release sits on the company share, where anyone with write access could change the
//! script between the build and the moment a packager runs it with their own rights. So
//! the copy on the share is never run in place: adtwrap renders the script again from the
//! project and company settings, refuses when the share's copy differs (its Authenticode
//! signature block aside, which a signed build appends), and runs a copy from a folder only
//! the current user can write. That copy keeps the signature, for AllSigned machines.
//!
//! The same goes for what the script hands on: the detection script (checked the same way)
//! and `Release\PSADT`, whose files must match the SHA-256 list the build wrote to its
//! manifest and, when the company signs its builds, carry valid signatures where they are
//! PowerShell. Both are copied to the private folder as they are checked, and the script is
//! given those copies, so nothing on the share is read after the check.
//!
//! Workspace ONE takes its files by hand, and Intune can, so for them the checked copies are
//! what adtwrap hands over: [`ws1_upload`] and [`intune_upload`] pack the checked release
//! anew in a folder of the user's own. The zip in `Release\WorkspaceONE` and the
//! `.intunewin` in `Release\Intune` are in no manifest and are never pointed to.
//!
//! The manifest lies on the same share. It is read once ([`BuiltManifest`]) and everything is
//! compared with that reading. Where the company requires an approval, a reviewer's signature
//! covers the manifest and so every file it lists ([`crate::approval`]).
//!
//! What this does not do: without that rule, someone who can write to the share can replace a
//! file and its line in the manifest together. Binaries are not signature-checked, and any
//! signer the machine trusts passes for PowerShell files.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use adtwrap_core::ProjectDir;
use adtwrap_types::Project;
use adtwrap_workspace::{Company, PackagePath, Settings};

use crate::resolved::Tool;
use crate::{Env, Error, Result, io};

pub const SCCM_SCRIPT: &str = "Publish-SCCM.ps1";

/// The application name the Publish-SCCM.ps1 of the package `Vendor\App` (its newest
/// version) or `Vendor\App\Version` creates.
pub(crate) fn configmgr_application(
    settings: &Settings,
    company: &Company,
    named: &str,
) -> Option<String> {
    let parts: Vec<&str> = named
        .split(['\\', '/'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    let (vendor, app, version) = match parts.as_slice() {
        [v, a] => (*v, *a, None),
        [v, a, n] => (*v, *a, Some(*n)),
        _ => return None,
    };
    let probe = PackagePath::new(&company.root, vendor, app, version.unwrap_or("0")).ok()?;
    let versions = match version {
        Some(_) => vec![probe.version.clone()],
        None => probe.siblings(),
    };
    versions.into_iter().find_map(|v| {
        let p = PackagePath {
            version: v,
            ..probe.clone()
        };
        let pd = ProjectDir::open(&p.project()).ok()?;
        Some(adtwrap_gen::package_name(
            &settings.package_pattern,
            &pd.project.app,
        ))
    })
}

/// The Configuration Manager script for `project`, exactly as a build writes it.
pub fn sccm_script(settings: &Settings, company: &Company, project: &Project, env: &Env) -> String {
    sccm_script_with(settings, company, project, env, &|pkg| {
        configmgr_application(settings, company, pkg)
    })
}

/// [`sccm_script`], with `application` naming the applications of the packages it depends on.
fn sccm_script_with(
    settings: &Settings,
    company: &Company,
    project: &Project,
    env: &Env,
    application: &dyn Fn(&str) -> Option<String>,
) -> String {
    let package_name = adtwrap_gen::package_name(&settings.package_pattern, &project.app);
    let detect_name = crate::build::detect_script_name(project);
    let s = &company.config.sccm;
    // The shared requirements and dependencies, with a package named by the application
    // its newest (or named) version's script creates.
    let mut resolved = project.clone();
    resolved.configmgr = project.configmgr_delivery(application);
    let project = &resolved;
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
            folder: sccm_folder(company, project).ok().flatten().as_deref(),
        },
    )
}

/// What Publish-SCCM.ps1 gives `project`'s application in Configuration Manager, field by
/// field; see [`adtwrap_gen::sccm::values`].
pub fn sccm_values(
    settings: &Settings,
    company: &Company,
    project: &Project,
) -> Vec<adtwrap_gen::docs::IntuneValue> {
    let package_name = adtwrap_gen::package_name(&settings.package_pattern, &project.app);
    let detect_name = crate::build::detect_script_name(project);
    let s = &company.config.sccm;
    let mut resolved = project.clone();
    resolved.configmgr =
        project.configmgr_delivery(&|pkg| configmgr_application(settings, company, pkg));
    adtwrap_gen::sccm::values(
        &resolved,
        &adtwrap_gen::sccm::SccmInfo {
            package_name: &package_name,
            site_server: s.site_server.as_deref(),
            site_code: s.site_code.as_deref(),
            content_share: s.content_share.as_deref(),
            dp_groups: &s.dp_groups,
            detect_script: &detect_name,
            generator: "",
            folder: None,
        },
    )
}

/// The console folder the company's `sccm.app_folder` names for `project`, or why it
/// cannot be used; `Ok(None)` when there is none.
pub fn sccm_folder(
    company: &Company,
    project: &Project,
) -> std::result::Result<Option<String>, String> {
    let template = company
        .config
        .sccm
        .app_folder
        .as_deref()
        .unwrap_or_default();
    adtwrap_gen::sccm::folder_path(template, &project.app.vendor, &project.app.name)
}

/// Opens a DCOM session to the site, as the console does, as the current user, and runs
/// the rest of the script with `$session` and `$namespace` set. The site server and code
/// reach it as environment variables, never as script text.
const SITE_SESSION: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$namespace = 'root\sms\site_' + $env:ADTWRAP_SITE_CODE
$session = New-CimSession -ComputerName $env:ADTWRAP_SITE_SERVER -SessionOption (New-CimSessionOption -Protocol Dcom)
try {
"#;
const SITE_SESSION_END: &str = r#"
}
finally {
    Remove-CimSession $session
}
"#;

/// The console folders of one kind: `SMS_ObjectContainerNode` with the object type
/// `ADTWRAP_FOLDER_TYPE` (6000 applications, 5000 device and 5001 user collections).
const FOLDERS_QUERY: &str = r#"
    $nodes = Get-CimInstance -CimSession $session -Namespace $namespace `
        -ClassName SMS_ObjectContainerNode -Filter ('ObjectType = ' + [int]$env:ADTWRAP_FOLDER_TYPE)
    ConvertTo-Json -Compress -InputObject @($nodes | ForEach-Object {
        @{ id = [int64]$_.ContainerNodeID; parent = [int64]$_.ParentContainerNodeID; name = [string]$_.Name }
    })
"#;

/// The applications, newest revision of each, as the console lists them.
const APPLICATIONS_QUERY: &str = r#"
    $apps = Get-CimInstance -CimSession $session -Namespace $namespace `
        -ClassName SMS_ApplicationLatest -Filter 'IsHidden = 0' -Property LocalizedDisplayName, IsExpired
    ConvertTo-Json -Compress -InputObject @($apps | ForEach-Object {
        @{ name = [string]$_.LocalizedDisplayName; retired = [bool]$_.IsExpired }
    })
"#;

/// The Active Directory groups the site has discovered, as `DOMAIN\Group`.
const AD_GROUPS_QUERY: &str = r#"
    $groups = Get-CimInstance -CimSession $session -Namespace $namespace `
        -ClassName SMS_R_UserGroup -Property UniqueUsergroupName
    ConvertTo-Json -Compress -InputObject @($groups | ForEach-Object { [string]$_.UniqueUsergroupName })
"#;

/// The distribution point groups, by name.
const DP_GROUPS_QUERY: &str = r#"
    $groups = Get-CimInstance -CimSession $session -Namespace $namespace `
        -ClassName SMS_DistributionPointGroup -Property Name
    ConvertTo-Json -Compress -InputObject @($groups | ForEach-Object { [string]$_.Name })
"#;

/// The collections, devices' and users', with their member counts.
const COLLECTIONS_QUERY: &str = r#"
    $all = Get-CimInstance -CimSession $session -Namespace $namespace `
        -ClassName SMS_Collection -Property Name, CollectionType, MemberCount
    ConvertTo-Json -Compress -InputObject @($all | ForEach-Object {
        @{ name = [string]$_.Name; kind = $(if ($_.CollectionType -eq 1) { 'user' } else { 'device' }); members = [int64]$_.MemberCount }
    })
"#;

/// A collection of the site, to deploy to.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SiteCollection {
    pub name: String,
    /// `device` or `user`.
    pub kind: String,
    pub members: i64,
}

/// How the application named `ADTWRAP_APP_NAME` stands in the site: whether it is there,
/// its content on the distribution points, and each deployment as the site last
/// summarized it. The name reaches WQL escaped as WQL escapes a string.
const STATUS_QUERY: &str = r#"
    $name = $env:ADTWRAP_APP_NAME.Replace('\', '\\').Replace("'", "\'")
    $app = @(Get-CimInstance -CimSession $session -Namespace $namespace `
        -ClassName SMS_ApplicationLatest -Filter "LocalizedDisplayName = '$name'" -Property LocalizedDisplayName)
    $content = @(Get-CimInstance -CimSession $session -Namespace $namespace `
        -ClassName SMS_ObjectContentExtraInfo -Filter "SoftwareName = '$name'")
    $deployments = @(Get-CimInstance -CimSession $session -Namespace $namespace `
        -ClassName SMS_DeploymentSummary -Filter "SoftwareName = '$name' AND FeatureType = 1")
    $counts = $null
    if ($content.Count) {
        $c = $content[0]
        $counts = @{ targeted = [int64]$c.Targeted; success = [int64]$c.NumberSuccess; in_progress = [int64]$c.NumberInProgress; errors = [int64]$c.NumberErrors; unknown = [int64]$c.NumberUnknown }
    }
    ConvertTo-Json -Compress -Depth 4 -InputObject @{
        found = [bool]$app.Count
        content = $counts
        deployments = @($deployments | ForEach-Object {
            @{
                collection = [string]$_.CollectionName
                required = ($_.DeploymentIntent -eq 1)
                summarized = [bool]$_.SummarizationTime
                targeted = [int64]$_.NumberTargeted; success = [int64]$_.NumberSuccess
                in_progress = [int64]$_.NumberInProgress; errors = [int64]$_.NumberErrors
                unknown = [int64]$_.NumberUnknown; other = [int64]$_.NumberOther
            }
        })
    }
"#;

/// The content of an application on its distribution points, as the console counts them.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ContentStatus {
    pub targeted: i64,
    pub success: i64,
    pub in_progress: i64,
    pub errors: i64,
    pub unknown: i64,
}

/// A deployment of an application, as the site last summarized it.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DeploymentStatus {
    pub collection: String,
    pub required: bool,
    /// False until the site has summarized it once; the counts are 0 until then.
    pub summarized: bool,
    pub targeted: i64,
    pub success: i64,
    pub in_progress: i64,
    pub errors: i64,
    pub unknown: i64,
    pub other: i64,
}

/// How an application stands in the site.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SccmStatus {
    /// Whether the site has an application of that name.
    pub found: bool,
    pub content: Option<ContentStatus>,
    pub deployments: Vec<DeploymentStatus>,
}

#[derive(serde::Deserialize)]
struct FolderNode {
    id: i64,
    parent: i64,
    name: String,
}

/// An application of the site, by the name supersedence and dependencies use.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SiteApplication {
    pub name: String,
    /// Retired in the console; it can still be superseded.
    pub retired: bool,
}

/// Runs `query` against the company's site and returns what it printed.
fn site_query(company: &Company, query: &str, what: &str) -> Result<String> {
    site_query_with(company, query, what, &[])
}

/// [`site_query`] with `vars` set in the script's environment, for values it must never
/// take as script text.
fn site_query_with(
    company: &Company,
    query: &str,
    what: &str,
    vars: &[(&str, &str)],
) -> Result<String> {
    let s = &company.config.sccm;
    let server = s.site_server.as_deref().map(str::trim).unwrap_or_default();
    let code = s.site_code.as_deref().map(str::trim).unwrap_or_default();
    if server.is_empty() || code.is_empty() {
        return Err(Error::Other(
            "set the site server and site code in the company's Configuration Manager settings"
                .into(),
        ));
    }
    if code.len() != 3 || !code.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(Error::Other(format!(
            "the site code {code} is not three letters or digits"
        )));
    }
    let mut cmd = adtwrap_process::powershell_command();
    cmd.env_remove("PSModulePath");
    cmd.env("ADTWRAP_SITE_SERVER", server);
    cmd.env("ADTWRAP_SITE_CODE", code);
    for (k, v) in vars {
        cmd.env(k, v);
    }
    let script = format!("{SITE_SESSION}{query}{SITE_SESSION_END}");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &adtwrap_psadt::encode_command(&script),
    ]);
    let out = cmd
        .output()
        .map_err(|e| Error::Other(format!("could not start PowerShell: {e}")))?;
    if !out.status.success() {
        let err = adtwrap_process::text(&out.stderr);
        let first = err.lines().map(str::trim).find(|l| !l.is_empty());
        return Err(Error::Other(format!(
            "could not read the {what} of site {code} on {server}: {}",
            first.unwrap_or("PowerShell failed")
        )));
    }
    Ok(adtwrap_process::text(&out.stdout).trim().to_string())
}

/// What a console folder holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FolderKind {
    Applications,
    DeviceCollections,
    UserCollections,
}

impl FolderKind {
    fn object_type(self) -> &'static str {
        match self {
            Self::Applications => "6000",
            Self::DeviceCollections => "5000",
            Self::UserCollections => "5001",
        }
    }
}

/// The console folders of `kind` of the company's site, as `A\B` paths sorted by name,
/// read as the user adtwrap runs as.
pub fn sccm_folders_of(company: &Company, kind: FolderKind) -> Result<Vec<String>> {
    let text = site_query_with(
        company,
        FOLDERS_QUERY,
        "folders",
        &[("ADTWRAP_FOLDER_TYPE", kind.object_type())],
    )?;
    let nodes: Vec<FolderNode> = serde_json::from_str(&text)
        .map_err(|e| Error::Other(format!("the folder list could not be read: {e}")))?;
    Ok(folder_paths(&nodes))
}

/// The applications of the company's site, sorted by name, read as the user adtwrap runs
/// as.
pub fn sccm_applications(company: &Company) -> Result<Vec<SiteApplication>> {
    let text = site_query(company, APPLICATIONS_QUERY, "applications")?;
    let mut apps: Vec<SiteApplication> = serde_json::from_str(&text)
        .map_err(|e| Error::Other(format!("the application list could not be read: {e}")))?;
    apps.retain(|a| !a.name.trim().is_empty());
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps.dedup_by(|a, b| a.name == b.name);
    Ok(apps)
}

/// How the application Publish-SCCM.ps1 makes for `project` stands in the company's site,
/// read as the user adtwrap runs as.
pub fn sccm_status(
    settings: &Settings,
    company: &Company,
    project: &Project,
) -> Result<SccmStatus> {
    let name = adtwrap_gen::package_name(&settings.package_pattern, &project.app);
    let text = site_query_with(
        company,
        STATUS_QUERY,
        "application status",
        &[("ADTWRAP_APP_NAME", &name)],
    )?;
    let mut status: SccmStatus = serde_json::from_str(&text)
        .map_err(|e| Error::Other(format!("the application status could not be read: {e}")))?;
    status
        .deployments
        .sort_by_key(|d| d.collection.to_lowercase());
    Ok(status)
}

/// The collections of the company's site, devices' first, each sorted by name, read as
/// the user adtwrap runs as.
pub fn sccm_collections(company: &Company) -> Result<Vec<SiteCollection>> {
    let text = site_query(company, COLLECTIONS_QUERY, "collections")?;
    let mut all: Vec<SiteCollection> = serde_json::from_str(&text)
        .map_err(|e| Error::Other(format!("the collection list could not be read: {e}")))?;
    all.retain(|c| !c.name.trim().is_empty());
    all.sort_by_key(|c| (c.kind != "device", c.name.to_lowercase()));
    Ok(all)
}

/// The Active Directory groups the company's site has discovered, as `DOMAIN\Group`
/// sorted by name, read as the user adtwrap runs as.
pub fn sccm_ad_groups(company: &Company) -> Result<Vec<String>> {
    let text = site_query(company, AD_GROUPS_QUERY, "AD groups")?;
    let mut groups: Vec<String> = serde_json::from_str(&text)
        .map_err(|e| Error::Other(format!("the AD group list could not be read: {e}")))?;
    groups.retain(|g| !g.trim().is_empty());
    groups.sort_by_key(|g| g.to_lowercase());
    groups.dedup();
    Ok(groups)
}

/// The distribution point groups of the company's site, sorted by name, read as the user
/// adtwrap runs as.
pub fn sccm_dp_groups(company: &Company) -> Result<Vec<String>> {
    let text = site_query(company, DP_GROUPS_QUERY, "distribution point groups")?;
    let mut groups: Vec<String> = serde_json::from_str(&text).map_err(|e| {
        Error::Other(format!(
            "the distribution point group list could not be read: {e}"
        ))
    })?;
    groups.retain(|g| !g.trim().is_empty());
    groups.sort_by_key(|g| g.to_lowercase());
    groups.dedup();
    Ok(groups)
}

/// `groups` as the one value Publish-SCCM.ps1 takes in `-DistributionPointGroupList`:
/// names separated by `;`. A name holding `;` or a control character is refused, as it
/// would be read as two names or none.
pub fn dp_group_list(groups: &[String]) -> Result<String> {
    let mut names = Vec::new();
    for g in groups {
        let g = g.trim();
        if g.is_empty() {
            continue;
        }
        if g.chars().any(|c| c == ';' || c.is_control()) {
            return Err(Error::Other(format!(
                "the distribution point group name {g:?} has a ; or a control character"
            )));
        }
        names.push(g);
    }
    Ok(names.join(";"))
}

/// `A\B` for every node whose parents reach the root (0); a node in a loop or under a
/// missing parent is left out.
fn folder_paths(nodes: &[FolderNode]) -> Vec<String> {
    let by_id: HashMap<i64, &FolderNode> = nodes.iter().map(|n| (n.id, n)).collect();
    let mut paths: Vec<String> = nodes
        .iter()
        .filter_map(|n| {
            let mut parts = vec![n.name.as_str()];
            let mut parent = n.parent;
            while parent != 0 {
                let p = by_id.get(&parent)?;
                if parts.len() > nodes.len() {
                    return None;
                }
                parts.push(p.name.as_str());
                parent = p.parent;
            }
            parts.reverse();
            Some(parts.join("\\"))
        })
        .collect();
    paths.sort_by_key(|p| p.to_lowercase());
    paths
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

/// Whether `script` (`Release\WorkspaceONE\Detect-<name>-WS1.ps1` on the share) is the
/// detection script adtwrap generates for `project`, its signature block aside. The UEM
/// console runs it as SYSTEM on every client, so a changed one must not be uploaded.
pub fn ws1_detect_untouched(project: &Project, env: &Env, script: &Path) -> bool {
    std::fs::read_to_string(script).is_ok_and(|text| is_ws1_detect(project, env, &text))
}

fn is_ws1_detect(project: &Project, env: &Env, text: &str) -> bool {
    without_signature(text)
        == adtwrap_gen::detect::render_with(
            project,
            &env.generator,
            adtwrap_gen::detect::Style::ExitCode,
        )
}

/// The files to upload in the Workspace ONE UEM console, in a folder of the user's own.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Ws1Upload {
    pub zip: PathBuf,
    pub detect_script: PathBuf,
}

/// Makes the files to upload in the UEM console for the package in `project_dir`, in a new
/// folder under `%LOCALAPPDATA%\adtwrap\WorkspaceONE`. It is kept for the upload, and
/// removed when files are made again more than a day later.
pub fn ws1_upload(
    settings: &Settings,
    company: &Company,
    project_dir: &Path,
    env: &Env,
) -> Result<Ws1Upload> {
    let dir = crate::winget::own_dir("WorkspaceONE", "upload-")?;
    ws1_upload_to(settings, company, project_dir, env, &dir).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&dir);
    })
}

/// [`ws1_upload`] into `dir`, which only the current user may be able to write. The approval,
/// the delivery settings and every file are checked as for the other tools
/// ([`checked_copy`]), and the zip is made from the checked copy.
pub fn ws1_upload_to(
    settings: &Settings,
    company: &Company,
    project_dir: &Path,
    env: &Env,
    dir: &Path,
) -> Result<Ws1Upload> {
    let pd = ProjectDir::open(project_dir)?;
    let project = &pd.project;
    let package = PackagePath::from_project_dir(&company.root, &pd.root).ok_or_else(|| {
        Error::Other(format!(
            "{} is not a Project folder inside {}",
            pd.root.display(),
            company.root.display()
        ))
    })?;
    let detect_name = crate::build::ws1_detect_script_name(project);
    let on_share = package.release_workspaceone().join(&detect_name);
    let Ok(detect) = std::fs::read_to_string(&on_share) else {
        return Err(Error::Other(
            "build the package first (with Workspace ONE switched on)".into(),
        ));
    };
    if !is_ws1_detect(project, env, &detect) {
        return Err(Error::Other(format!(
            "{} is not the detection script adtwrap generates for this package. Build the \
             package again first.",
            on_share.display()
        )));
    }
    let work = private_dir("adtwrap-ws1-")?;
    let checked = checked_copy(company, project, &package, env, work.path())?;
    let detect_script = dir.join(&detect_name);
    std::fs::write(&detect_script, &detect).map_err(io(&detect_script))?;
    if crate::sign::enabled(company)
        && !adtwrap_inspect::verify_signature(&detect_script).is_some_and(|s| s.valid)
    {
        return Err(Error::Other(format!(
            "{} has no valid signature, though the company signs its builds. Build the \
             package again first.",
            on_share.display()
        )));
    }
    let package_name = adtwrap_gen::package_name(&settings.package_pattern, &project.app);
    let zip = dir.join(format!("{package_name}.zip"));
    ws1_zip(&checked.content, &zip)?;
    Ok(Ws1Upload { zip, detect_script })
}

/// The files to upload by hand in the Intune admin center, in a folder of the user's own.
#[derive(Debug, Clone, serde::Serialize)]
pub struct IntuneUpload {
    pub intunewin: PathBuf,
    pub detect_script: PathBuf,
}

/// Makes the files for adding the package in `project_dir` to Intune by hand, in a new
/// folder under `%LOCALAPPDATA%\adtwrap\Intune`, kept as [`ws1_upload`] keeps its own.
pub fn intune_upload(
    settings: &Settings,
    company: &Company,
    project_dir: &Path,
    env: &Env,
) -> Result<IntuneUpload> {
    let dir = crate::winget::own_dir("Intune", "upload-")?;
    intune_upload_to(settings, company, project_dir, env, &dir).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&dir);
    })
}

/// [`intune_upload`] into `dir`, which only the current user may be able to write. The build
/// is checked as for a publish through Graph ([`checked_copy`]) and packed from that copy.
pub fn intune_upload_to(
    settings: &Settings,
    company: &Company,
    project_dir: &Path,
    env: &Env,
    dir: &Path,
) -> Result<IntuneUpload> {
    let settings = &crate::effective(settings, company);
    if !settings.features.intune {
        return Err(Error::Other(
            "Intune is switched off in Settings → Publishing.".into(),
        ));
    }
    let pd = ProjectDir::open(project_dir)?;
    let project = &pd.project;
    let package = PackagePath::from_project_dir(&company.root, &pd.root).ok_or_else(|| {
        Error::Other(format!(
            "{} is not a Project folder inside {}",
            pd.root.display(),
            company.root.display()
        ))
    })?;
    let work = private_dir("adtwrap-intune-")?;
    let checked = checked_copy(company, project, &package, env, work.path())?;
    let detect_script = dir.join(crate::build::detect_script_name(project));
    std::fs::copy(&checked.detection, &detect_script).map_err(io(&detect_script))?;
    let package_name = adtwrap_gen::package_name(&settings.package_pattern, &project.app);
    let intunewin = dir.join(format!("{package_name}.intunewin"));
    adtwrap_intune::pack(&checked.content, "Invoke-AppDeployToolkit.exe", &intunewin)
        .map_err(|e| Error::Other(format!("Intune package: {e}")))?;
    Ok(IntuneUpload {
        intunewin,
        detect_script,
    })
}

/// Zips `content` (`Release\PSADT`) to `out` with the launcher at its root, and gives the
/// size. It is written straight to the file, never held in memory.
pub(crate) fn ws1_zip(content: &Path, out: &Path) -> Result<u64> {
    let file = std::fs::File::create(out).map_err(io(out))?;
    Ok(
        adtwrap_intune::zip_folder_to(content, std::io::BufWriter::new(file))
            .map_err(|e| Error::Other(format!("Workspace ONE package: {e}")))?
            .into_inner()
            .map_err(|e| Error::Other(format!("{}: {}", out.display(), e.error())))?
            .metadata()
            .map_err(io(out))?
            .len(),
    )
}

/// A checked copy of `Publish-SCCM.ps1`, ready to run as `powershell.exe -File <script>
/// -Release <release> -Content <content> -Detection <detection>`. The private folder is
/// removed when this is dropped, so keep it until the script has finished.
pub struct SccmScript {
    _dir: tempfile::TempDir,
    pub script: PathBuf,
    /// The package's `Release` folder on the share, for the script's `-Release`.
    pub release: PathBuf,
    /// The checked copy of `Release\PSADT`, for `-Content`.
    pub content: PathBuf,
    /// The checked copy of the detection script, for `-Detection`.
    pub detection: PathBuf,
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
    let dir = private_dir("adtwrap-sccm-")?;
    let checked = checked_copy(company, &pd.project, &package, env, dir.path());
    // With an approval required, the applications are those the approved build names, not
    // what the other packages' folders say now.
    let text = match &checked {
        Ok(c) if crate::approval::required(company) => {
            let targets = crate::resolved::checked(
                settings,
                company,
                &package,
                &pd.project,
                &c.manifest,
                Tool::ConfigMgr,
            )?;
            sccm_script_with(settings, company, &pd.project, env, &|pkg| {
                targets.get(pkg)?.configmgr.clone()
            })
        }
        _ => sccm_script(settings, company, &pd.project, env),
    };
    if without_signature(&on_share) != text {
        return Err(Error::Other(format!(
            "{} is not the script adtwrap generates for this package: it was changed after \
             the build, or the package or company settings changed since. Build the package \
             again before publishing.",
            built.display()
        )));
    }
    let checked = checked?;
    let script = dir.path().join(SCCM_SCRIPT);
    std::fs::write(&script, &on_share).map_err(io(&script))?;
    Ok(SccmScript {
        _dir: dir,
        script,
        release,
        content: checked.content,
        detection: checked.detection,
    })
}

/// A temporary folder only the current user can write.
pub(crate) fn private_dir(prefix: &str) -> Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .map_err(io(std::env::temp_dir()))
}

/// What a publish hands on, checked and copied out of the share.
pub(crate) struct Checked {
    /// The copy of `Release\PSADT`.
    pub content: PathBuf,
    /// The copy of the detection script.
    pub detection: PathBuf,
    /// Its text, signature block included.
    pub detection_text: String,
    /// The manifest both were checked against.
    pub manifest: BuiltManifest,
}

/// Copies the detection script and `Release\PSADT` of `package` into `dir`, checking the
/// script against the one adtwrap generates for `project` and every file of the release
/// against the build's manifest. Configuration Manager and Intune run both as SYSTEM on
/// every client, so nothing changed on the share since the build may go out.
pub(crate) fn checked_copy(
    company: &Company,
    project: &Project,
    package: &PackagePath,
    env: &Env,
    dir: &Path,
) -> Result<Checked> {
    let manifest = BuiltManifest::read(package)?;
    crate::approval::check_publish(company, package, &manifest)?;
    check_delivery(project, &manifest)?;
    release_of(company, project, package, manifest, env, dir)
}

/// The build's manifest as it was read, once: someone who changes the one on the share
/// between two checks changes nothing here.
pub(crate) struct BuiltManifest {
    /// Where it was read, for messages.
    pub path: PathBuf,
    pub text: String,
}

impl BuiltManifest {
    pub fn read(package: &PackagePath) -> Result<Self> {
        let path = package
            .release_detection()
            .join(adtwrap_workspace::index::MANIFEST);
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(Self { path, text }),
            Err(e) => Err(Error::Other(format!(
                "{} cannot be read ({e}). Build the package again first.",
                path.display()
            ))),
        }
    }

    pub fn sha256(&self) -> String {
        crate::sha256(self.text.as_bytes())
    }
}

/// Refuses a `project` whose detection, requirement scripts or other delivery settings
/// ([`crate::build::delivery_sha256`]) are not those the package was built with: they go to
/// the deployment tools from `adtwrap.toml`, and the approval is of the build.
pub(crate) fn check_delivery(project: &Project, manifest: &BuiltManifest) -> Result<()> {
    #[derive(serde::Deserialize)]
    struct Built {
        delivery_sha256: Option<String>,
    }
    let again = |what: String| Error::Other(format!("{what}. Build the package again first."));
    let built: Built = serde_json::from_str(&manifest.text)
        .map_err(|_| again(format!("{} cannot be read", manifest.path.display())))?;
    match built.delivery_sha256 {
        Some(sha) if sha.eq_ignore_ascii_case(&crate::build::delivery_sha256(project)) => Ok(()),
        Some(_) => Err(again(
            "The detection, requirements, dependencies or other delivery settings were changed after the build".into(),
        )),
        None => Err(again(format!(
            "{} was written by an earlier adtwrap, without the delivery settings",
            manifest.path.display()
        ))),
    }
}

/// [`checked_copy`] without the approval check, for a test on this machine: the release
/// is run elevated there, so it too must be exactly what the build made.
pub(crate) fn checked_release(
    company: &Company,
    project: &Project,
    package: &PackagePath,
    env: &Env,
    dir: &Path,
) -> Result<Checked> {
    let manifest = BuiltManifest::read(package)?;
    release_of(company, project, package, manifest, env, dir)
}

fn release_of(
    company: &Company,
    project: &Project,
    package: &PackagePath,
    manifest: BuiltManifest,
    env: &Env,
    dir: &Path,
) -> Result<Checked> {
    let release = package.release();
    let detect_name = crate::build::detect_script_name(project);
    let detection = release.join("Detection").join(&detect_name);
    let detect = std::fs::read_to_string(&detection).unwrap_or_default();
    if without_signature(&detect) != adtwrap_gen::detect::render(project, &env.generator) {
        return Err(Error::Other(format!(
            "{} is not the detection script adtwrap generates for this package. Build the \
             package again first.",
            detection.display()
        )));
    }
    let private_detection = dir.join(&detect_name);
    std::fs::write(&private_detection, &detect).map_err(io(&private_detection))?;
    let content = dir.join("PSADT");
    copy_checked(
        &release.join("PSADT"),
        &manifest,
        &content,
        crate::sign::enabled(company),
    )?;
    if crate::sign::enabled(company)
        && !adtwrap_inspect::verify_signature(&private_detection).is_some_and(|s| s.valid)
    {
        return Err(Error::Other(format!(
            "{} has no valid signature, though the company signs its builds. Build the \
             package again first.",
            detection.display()
        )));
    }
    Ok(Checked {
        content,
        detection: private_detection,
        detection_text: detect,
        manifest,
    })
}

/// The Configuration Manager console's `bin\i386` folder, as `SMS_ADMIN_UI_PATH` names it,
/// when its PowerShell module is there. The process's own environment is asked first, then
/// the machine's as the registry holds it now, so a console installed while adtwrap (or
/// what started it) was running is found without signing out.
pub fn console_path() -> Option<String> {
    let from_process = std::env::var("SMS_ADMIN_UI_PATH").ok();
    [from_process, machine_env("SMS_ADMIN_UI_PATH")]
        .into_iter()
        .flatten()
        .map(|p| p.trim().to_string())
        .find(|p| {
            !p.is_empty()
                && Path::new(p)
                    .parent()
                    .is_some_and(|bin| bin.join("ConfigurationManager.psd1").is_file())
        })
}

/// A variable of the machine's environment, read from the registry as Windows holds it.
#[cfg(windows)]
#[allow(unsafe_code)]
fn machine_env(name: &str) -> Option<String> {
    use windows::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW,
    };
    use windows::core::HSTRING;
    let key = HSTRING::from(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment");
    let value = HSTRING::from(name);
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: the buffer and its size in bytes are passed together; RegGetValueW writes at
    // most `size` bytes and sets `size` to what it wrote.
    let ok = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &key,
            &value,
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if ok.is_err() {
        return None;
    }
    // An expanded value's size is the unexpanded one's, which can be longer: the text ends at
    // its first NUL, whatever the size says.
    let len = (size as usize / 2).min(buf.len());
    let end = buf[..len].iter().position(|&c| c == 0).unwrap_or(len);
    Some(String::from_utf16_lossy(&buf[..end])).filter(|s| !s.is_empty())
}

#[cfg(not(windows))]
fn machine_env(_: &str) -> Option<String> {
    None
}

/// Where publish logs are kept: `Documentation\PublishLogs`, which a build leaves alone and
/// a new version does not copy.
pub const PUBLISH_LOGS: &str = "PublishLogs";

/// A new log file for a publish to `to` (`ConfigMgr`), named by the time it started, with
/// `-dryrun` for a dry run, made in `Documentation\PublishLogs`. A link where the folder or
/// the file should be is refused, so a log is never written somewhere else.
pub fn new_publish_log(
    package: &PackagePath,
    to: &str,
    what_if: bool,
    env: &Env,
) -> Result<(PathBuf, std::fs::File)> {
    let dir = package.documentation().join(PUBLISH_LOGS);
    for d in [package.documentation(), dir.clone()] {
        if std::fs::symlink_metadata(&d)
            .is_ok_and(|m| m.file_type().is_symlink() || is_junction(&m))
        {
            return Err(Error::Other(format!("{} is a link", d.display())));
        }
    }
    std::fs::create_dir_all(&dir).map_err(io(&dir))?;
    let stamp: String = env
        .datetime
        .get(..16)
        .unwrap_or(&env.date)
        .chars()
        .map(|c| match c {
            'T' => '_',
            ':' => '-',
            c => c,
        })
        .collect();
    let base = format!("{to}-{stamp}{}", if what_if { "-dryrun" } else { "" });
    // A second publish in the same minute gets a number rather than overwriting the first.
    for n in 1..100 {
        let name = if n == 1 {
            format!("{base}.log")
        } else {
            format!("{base}-{n}.log")
        };
        let path = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io(&path)(e)),
        }
    }
    Err(Error::Other(format!("too many publish logs named {base}")))
}

#[cfg(windows)]
fn is_junction(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}
#[cfg(not(windows))]
fn is_junction(_: &std::fs::Metadata) -> bool {
    false
}

/// Notes a publication in the package's `published.json` and the company index. Failing to
/// note it does not fail the publish, which has happened.
pub fn record(company: &Company, package: &PackagePath, to: &str, id: Option<String>, env: &Env) {
    let when = env
        .datetime
        .get(..16)
        .unwrap_or(&env.date)
        .replace('T', " ");
    let entry = adtwrap_workspace::index::Published {
        to: to.into(),
        when,
        by: env.user.clone(),
        id,
    };
    if adtwrap_workspace::index::record_published(package, entry).is_ok() {
        let _turn = adtwrap_workspace::lock::company(&company.root);
        let mut idx = adtwrap_workspace::index::Index::load(&company.root).unwrap_or_default();
        if !idx.entries.is_empty() {
            idx.upsert(adtwrap_workspace::index::entry_for(package));
            let _ = idx.save(&company.root);
        }
    }
}

#[derive(serde::Deserialize)]
struct BuiltFiles {
    /// 3 and up list every file with its SHA-256.
    #[serde(default)]
    schema: u32,
    files: Vec<crate::build::ManifestFile>,
}

/// The toolkit files every built `Release\PSADT` holds; a list without them is not a build.
const REQUIRED: [&str; 3] = [
    "Invoke-AppDeployToolkit.exe",
    "Invoke-AppDeployToolkit.ps1",
    r"PSAppDeployToolkit\PSAppDeployToolkit.psd1",
];

/// The manifest's way of naming a file, compared as Windows compares paths.
pub(crate) fn manifest_key(rel: &str) -> String {
    rel.replace('/', "\\").to_lowercase()
}

/// Copies `source` (`Release\PSADT`) to `dest`, file by file, checking each file's SHA-256
/// against `manifest` from the bytes it copies, so the copy is exactly what was checked.
/// The files must be those the build listed, no more and no fewer, and no links. With
/// `signed`, every PowerShell file of the copy must carry a valid Authenticode signature.
pub(crate) fn copy_checked(
    source: &Path,
    manifest: &BuiltManifest,
    dest: &Path,
    signed: bool,
) -> Result<()> {
    let again = |what: String| Error::Other(format!("{what}. Build the package again first."));
    let built: BuiltFiles = serde_json::from_str(&manifest.text)
        .map_err(|_| again(format!("{} cannot be read", manifest.path.display())))?;
    let earlier = || {
        again(format!(
            "{} was written by an earlier adtwrap, without the files' SHA-256",
            manifest.path.display()
        ))
    };
    if built.schema < crate::build::MANIFEST_SCHEMA {
        return Err(earlier());
    }
    // The original spelling of each path, for messages.
    let mut expected = HashMap::new();
    for f in built.files {
        let Some(hash) = f.sha256 else {
            return Err(earlier());
        };
        expected.insert(manifest_key(&f.path), (f.path, hash.to_lowercase()));
    }
    // An empty or partial list would let robocopy /MIR empty the content folder.
    if let Some(core) = REQUIRED
        .iter()
        .find(|r| !expected.contains_key(&manifest_key(r)))
    {
        return Err(again(format!(
            "{} does not list {core}",
            manifest.path.display()
        )));
    }
    if !source.is_dir() {
        return Err(Error::Other(format!(
            "{} is missing: build the package first",
            source.display()
        )));
    }
    let mut copied = Vec::new();
    for entry in walkdir::WalkDir::new(source) {
        let entry = entry.map_err(|e| Error::Other(format!("{}: {e}", source.display())))?;
        let path = entry.path();
        if entry.path_is_symlink() {
            return Err(again(format!("{} is a link", path.display())));
        }
        let rel = path.strip_prefix(source).unwrap_or(path);
        let to = dest.join(rel);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&to).map_err(io(&to))?;
            continue;
        }
        let key = manifest_key(&rel.display().to_string());
        let Some((_, want)) = expected.remove(&key) else {
            return Err(again(format!(
                "{} is not one of the files the build wrote",
                path.display()
            )));
        };
        if copy_hashed(path, &to)? != want {
            return Err(again(format!(
                "{} was changed after the build",
                path.display()
            )));
        }
        copied.push(to);
    }
    let mut missing: Vec<String> = expected.into_values().map(|(path, _)| path).collect();
    missing.sort();
    if let Some(missing) = missing.first() {
        return Err(again(format!(
            "{} is missing from {}",
            missing,
            source.display()
        )));
    }
    if signed {
        for f in copied.iter().filter(|f| is_powershell(f)) {
            if !adtwrap_inspect::verify_signature(f).is_some_and(|s| s.valid) {
                let rel = f.strip_prefix(dest).unwrap_or(f);
                return Err(again(format!(
                    "{} has no valid signature, though the company signs its builds",
                    source.join(rel).display()
                )));
            }
        }
    }
    Ok(())
}

pub(crate) fn is_powershell(f: &Path) -> bool {
    f.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["ps1", "psm1", "psd1"]
            .iter()
            .any(|x| x.eq_ignore_ascii_case(e))
    })
}

/// Copies `from` to `to` and returns the SHA-256 of the bytes copied.
fn copy_hashed(from: &Path, to: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut src = std::fs::File::open(from).map_err(io(from))?;
    let mut out = std::fs::File::create(to).map_err(io(to))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = src.read(&mut buf).map_err(io(from))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(io(to))?;
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// `script` without the signature block `Set-AuthenticodeSignature` appends: the lines from
/// `# SIG # Begin signature block` to `# SIG # End signature block` at the very end, when
/// every line between is `# ` and base64. Anything else (code, `#Requires`, a lone line
/// break) leaves the script as it is, so it is compared, and refused.
pub(crate) fn without_signature(script: &str) -> &str {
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

    #[test]
    fn a_status_reads_as_the_query_writes_it() {
        let text = r#"{"found":true,"content":{"targeted":1,"success":1,"in_progress":0,"errors":0,"unknown":0},"deployments":[{"collection":"Pilot","required":false,"summarized":false,"targeted":0,"success":0,"in_progress":0,"errors":0,"unknown":0,"other":0}]}"#;
        let s: SccmStatus = serde_json::from_str(text).unwrap();
        assert!(s.found && s.content.unwrap().success == 1);
        assert_eq!(s.deployments[0].collection, "Pilot");
        let none: SccmStatus =
            serde_json::from_str(r#"{"found":false,"content":null,"deployments":[]}"#).unwrap();
        assert!(!none.found && none.content.is_none());
    }

    #[test]
    fn dp_groups_join_into_one_value_and_a_semicolon_is_refused() {
        let g = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            dp_group_list(&g(&["Corp DPs", " Branch ", ""])).unwrap(),
            "Corp DPs;Branch"
        );
        assert_eq!(dp_group_list(&[]).unwrap(), "");
        assert!(dp_group_list(&g(&["A;B"])).is_err());
        assert!(dp_group_list(&g(&["A\nB"])).is_err());
    }
    use crate::{NewRequest, new_package};

    #[cfg(windows)]
    #[test]
    fn the_machine_environment_is_read_from_the_registry() {
        // Every Windows has these in the machine's environment.
        assert!(machine_env("OS").is_some_and(|v| v == "Windows_NT"));
        let comspec = machine_env("ComSpec");
        assert!(
            comspec
                .as_deref()
                .is_some_and(|v| v.to_lowercase().ends_with("cmd.exe")),
            "{comspec:?}"
        );
        assert_eq!(machine_env("ADTWRAP_SURELY_NOT_SET"), None);
    }

    #[test]
    fn publish_logs_are_named_by_time_and_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let p = PackagePath::new(dir.path(), "Igor Pavlov", "7-Zip", "23.01").unwrap();
        let mut env = Env::fixed("tester", "2026-11-27");
        env.datetime = "2026-11-27T13:07:42+01:00".into();
        let (a, _) = new_publish_log(&p, "ConfigMgr", false, &env).unwrap();
        let (b, _) = new_publish_log(&p, "ConfigMgr", false, &env).unwrap();
        let (c, _) = new_publish_log(&p, "ConfigMgr", true, &env).unwrap();
        let name = |f: &Path| f.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name(&a), "ConfigMgr-2026-11-27_13-07.log");
        assert_eq!(name(&b), "ConfigMgr-2026-11-27_13-07-2.log");
        assert_eq!(name(&c), "ConfigMgr-2026-11-27_13-07-dryrun.log");
        assert_eq!(a.parent().unwrap(), p.documentation().join(PUBLISH_LOGS));
    }

    #[cfg(windows)]
    #[test]
    fn a_publish_log_is_not_written_through_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let p = PackagePath::new(dir.path(), "V", "A", "1.0").unwrap();
        std::fs::create_dir_all(p.documentation()).unwrap();
        let link = p.documentation().join(PUBLISH_LOGS);
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap();
        assert!(made.status.success());
        let e = new_publish_log(&p, "ConfigMgr", false, &Env::fixed("tester", "2026-11-27"))
            .unwrap_err();
        assert!(e.to_string().contains("is a link"), "{e}");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    }

    #[test]
    fn folders_become_paths_from_the_root() {
        let n = |id, parent, name: &str| FolderNode {
            id,
            parent,
            name: name.into(),
        };
        let nodes = vec![
            n(3, 2, "Igor Pavlov"),
            n(2, 0, "Vendors"),
            n(4, 0, "adtwrap test"),
            // Under a parent that is not in the list, and in a loop: both left out.
            n(5, 99, "Orphan"),
            n(6, 7, "Loop A"),
            n(7, 6, "Loop B"),
        ];
        assert_eq!(
            folder_paths(&nodes),
            vec!["adtwrap test", "Vendors", r"Vendors\Igor Pavlov"]
        );
    }

    #[test]
    fn folders_need_a_site_and_a_plain_site_code() {
        let dir = tempfile::tempdir().unwrap();
        let mut c = Company::init("C", dir.path()).unwrap();
        assert!(sccm_folders_of(&c, FolderKind::Applications).is_err());
        c.config.sccm.site_server = Some("cm01".into());
        c.config.sccm.site_code = Some("C';x".into());
        let e = sccm_folders_of(&c, FolderKind::Applications)
            .unwrap_err()
            .to_string();
        assert!(e.contains("three letters or digits"), "{e}");
    }

    /// `Release\PSADT` with `files`, and a manifest that lists them as a build does.
    fn write_built(release: &Path, project: &Project, files: &[(&str, &str)]) {
        let psadt = release.join("PSADT");
        let mut listed = Vec::new();
        for (rel, text) in files {
            let f = psadt.join(rel);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, text).unwrap();
            listed.push(serde_json::json!({
                "path": rel.replace('/', "\\"),
                "size": text.len(),
                "sha256": adtwrap_inspect::sha256_file(&f).unwrap(),
            }));
        }
        let manifest = release
            .join("Detection")
            .join(adtwrap_workspace::index::MANIFEST);
        std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        std::fs::write(
            &manifest,
            serde_json::json!({
                "schema": crate::build::MANIFEST_SCHEMA,
                "delivery_sha256": crate::build::delivery_sha256(project),
                "files": listed,
            })
            .to_string(),
        )
        .unwrap();
    }

    #[test]
    fn a_package_dependency_gets_its_configmgr_application_name() {
        let tmp = tempfile::tempdir().unwrap();
        let company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        let settings = Settings::default();
        for v in ["8.0", "9.0"] {
            PackagePath::new(&company.root, "Microsoft", "Runtime", v)
                .unwrap()
                .create(
                    Project::new(adtwrap_types::App::new("Microsoft", "Runtime", v)),
                    "",
                )
                .unwrap();
        }
        let newest = adtwrap_gen::package_name(
            &settings.package_pattern,
            &adtwrap_types::App::new("Microsoft", "Runtime", "9.0"),
        );
        assert_eq!(
            configmgr_application(&settings, &company, "Microsoft\\Runtime").as_deref(),
            Some(newest.as_str())
        );
        let named = adtwrap_gen::package_name(
            &settings.package_pattern,
            &adtwrap_types::App::new("Microsoft", "Runtime", "8.0"),
        );
        assert_eq!(
            configmgr_application(&settings, &company, "Microsoft/Runtime/8.0").as_deref(),
            Some(named.as_str())
        );
        assert!(configmgr_application(&settings, &company, "Nobody\\Nothing").is_none());

        let mut p = Project::new(adtwrap_types::App::new("V", "A", "1.0"));
        p.dependencies.push(adtwrap_types::Dependency {
            package: Some("Microsoft\\Runtime".into()),
            ..Default::default()
        });
        p.requirements.min_memory_mb = Some(4096);
        let script = sccm_script(
            &settings,
            &company,
            &p,
            &Env::fixed("A. Selle", "2026-10-25"),
        );
        assert!(script.contains(&format!("Name = '{newest}'")), "{script}");
        assert!(script.contains("Total physical memory"), "{script}");
    }

    /// The scripts and settings a publish takes from `adtwrap.toml` are those of the build,
    /// also when the detection script on the share was changed to match.
    #[test]
    fn delivery_settings_changed_after_the_build_are_not_published() {
        use adtwrap_types::{Dependency, DetectionRule, InstallAs, RequirementScript};
        let tmp = tempfile::tempdir().unwrap();
        let company = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        let env = Env::fixed("A. Selle", "2026-10-25");
        let p = PackagePath::new(&company.root, "V", "A", "1.0").unwrap();
        let built = Project::new(adtwrap_types::App::new("V", "A", "1.0"));
        let files = REQUIRED.map(|f| (f, "x"));
        let check = |project: &Project| {
            write_built(&p.release(), &built, &files);
            std::fs::write(
                p.release_detection()
                    .join(crate::build::detect_script_name(project)),
                adtwrap_gen::detect::render(project, &env.generator),
            )
            .unwrap();
            let dir = tempfile::tempdir().unwrap();
            checked_copy(&company, project, &p, &env, dir.path())
                .map(|_| ())
                .map_err(|e| e.to_string())
        };
        check(&built).unwrap();

        // What is only shown may change without a new build.
        let mut shown = built.clone();
        shown.app.description = Some("Better words".into());
        shown.portal.notes = Some("A note".into());
        check(&shown).unwrap();

        type Change = fn(&mut Project);
        let changes: [(&str, Change); 6] = [
            ("detection", |p| {
                p.detection.push(DetectionRule::Script {
                    script: "iex 'calc'".into(),
                })
            }),
            ("requirement script", |p| {
                p.intune.requirement_scripts.push(RequirementScript {
                    name: "x".into(),
                    script: "iex 'calc'; 'True'".into(),
                    ..Default::default()
                })
            }),
            ("native detection", |p| {
                p.intune.native_detection = Some(true)
            }),
            ("account", |p| p.deployment.install_as = InstallAs::User),
            ("dependency", |p| {
                p.dependencies.push(Dependency {
                    intune_app_id: Some("11111111-2222-3333-4444-555555555555".into()),
                    ..Default::default()
                })
            }),
            ("supersedence", |p| {
                p.configmgr.supersedes.push(Default::default())
            }),
        ];
        for (what, change) in changes {
            let mut project = built.clone();
            change(&mut project);
            let err = check(&project).unwrap_err();
            assert!(err.contains("changed after the build"), "{what}: {err}");
        }
    }

    #[test]
    fn a_changed_ws1_detection_script_is_noticed() {
        let tmp = tempfile::tempdir().unwrap();
        let env = Env::fixed("A. Selle", "2026-10-25");
        let project = Project::new(adtwrap_types::App::new("V", "A", "1.0"));
        let f = tmp.path().join("Detect-A-WS1.ps1");
        assert!(
            !ws1_detect_untouched(&project, &env, &f),
            "a missing script"
        );
        let text = adtwrap_gen::detect::render_with(
            &project,
            &env.generator,
            adtwrap_gen::detect::Style::ExitCode,
        );
        std::fs::write(&f, &text).unwrap();
        assert!(ws1_detect_untouched(&project, &env, &f));
        let block = "# SIG # Begin signature block\r\n# MIIx\r\n# SIG # End signature block\r\n";
        std::fs::write(&f, format!("{text}\r\n{block}")).unwrap();
        assert!(ws1_detect_untouched(&project, &env, &f), "signed");
        std::fs::write(&f, text.replace("exit 1", "exit 0")).unwrap();
        assert!(!ws1_detect_untouched(&project, &env, &f));
    }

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
        assert!(err.contains("cannot be read"), "{err}");
        write_built(&release, &project, &[]);
        let err = sccm_script_to_run(&settings, &company, &made.project_dir, &env)
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("is not the detection script"), "{err}");
        let detection = release
            .join("Detection")
            .join(crate::build::detect_script_name(&project));
        let detect = adtwrap_gen::detect::render(&project, &env.generator);
        std::fs::create_dir_all(detection.parent().unwrap()).unwrap();
        std::fs::write(&detection, &detect).unwrap();
        let err = sccm_script_to_run(&settings, &company, &made.project_dir, &env)
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("does not list"), "{err}");
        let psadt_files = [
            ("Invoke-AppDeployToolkit.exe", "launcher"),
            (
                "Invoke-AppDeployToolkit.ps1",
                "Write-Output 'ok'
",
            ),
            ("PSAppDeployToolkit/PSAppDeployToolkit.psd1", "@{}"),
            ("Files/7z2409-x64.msi", "msi"),
        ];
        write_built(&release, &project, &psadt_files);
        let run = sccm_script_to_run(&settings, &company, &made.project_dir, &env).unwrap();
        assert_eq!(run.release, release);
        assert!(!run.script.starts_with(&company.root));
        assert_eq!(std::fs::read_to_string(&run.script).unwrap(), text);
        // The script gets checked copies of the detection script and Release\PSADT.
        for f in [&run.detection, &run.content] {
            assert!(
                f.starts_with(run.script.parent().unwrap()),
                "{}",
                f.display()
            );
        }
        assert_eq!(std::fs::read_to_string(&run.detection).unwrap(), detect);
        assert_eq!(
            std::fs::read_to_string(run.content.join("Files").join("7z2409-x64.msi")).unwrap(),
            "msi"
        );
        let private = run.script.clone();
        drop(run);
        assert!(!private.exists(), "the private copy is removed");

        // Release\PSADT must be exactly as built.
        let psadt = release.join("PSADT");
        let refused = |why: &str| {
            let err = sccm_script_to_run(&settings, &company, &made.project_dir, &env)
                .err()
                .unwrap()
                .to_string();
            assert!(err.contains(why), "{err}");
        };
        std::fs::write(psadt.join("Files").join("7z2409-x64.msi"), "evil").unwrap();
        refused("was changed after the build");
        write_built(&release, &project, &psadt_files);
        std::fs::write(psadt.join("Files").join("evil.dll"), "evil").unwrap();
        refused("is not one of the files the build wrote");
        std::fs::remove_file(psadt.join("Files").join("evil.dll")).unwrap();
        std::fs::remove_file(psadt.join("Files").join("7z2409-x64.msi")).unwrap();
        refused("is missing");
        write_built(&release, &project, &psadt_files);
        let manifest = release
            .join("Detection")
            .join(adtwrap_workspace::index::MANIFEST);
        let listed = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(&manifest, listed.replace("\"sha256\"", "\"sha\"")).unwrap();
        refused("earlier adtwrap");
        std::fs::write(&manifest, listed.replace("\"schema\":3", "\"schema\":2")).unwrap();
        refused("earlier adtwrap");
        // An empty list (and an empty folder) would let robocopy empty the content share.
        std::fs::remove_dir_all(&psadt).unwrap();
        write_built(&release, &project, &[]);
        refused("does not list Invoke-AppDeployToolkit.exe");
        write_built(&release, &project, &psadt_files);
        // A company that signs its builds: unsigned PowerShell is refused.
        let mut signing = company.clone();
        signing.config.signing.method = adtwrap_workspace::company::SigningMethod::Thumbprint;
        let err = sccm_script_to_run(&settings, &signing, &made.project_dir, &env)
            .err()
            .unwrap()
            .to_string();
        assert!(
            err.contains("Invoke-AppDeployToolkit.ps1 has no valid signature"),
            "{err}"
        );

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
