//! What the backend commands return, as far as the window reads it. Fields the window
//! does not need are left out; settings and company changes go back as JSON patches, so
//! nothing here has to mirror a type completely.

use std::collections::BTreeMap;

use adtwrap_types::{Arch, Diagnostic, Project};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AppInfo {
    pub settings: Settings,
    pub settings_dir: String,
    pub settings_error: Option<String>,
    pub user: String,
    pub machine: String,
    pub cache_dir: String,
    #[serde(default)]
    pub sandbox_default: String,
    pub psadt_cached: Vec<String>,
    pub psadt_local: Vec<String>,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub companies: Vec<CompanyRef>,
    /// The folders the team's companies live in, where new ones are looked for.
    #[serde(default)]
    pub company_roots: Vec<String>,
    pub active_company: Option<String>,
    pub features: Features,
    pub paths: Paths,
    pub psadt: Psadt,
    pub appearance: Appearance,
    pub sandbox: SandboxSettings,
    pub package_pattern: String,
    pub startup: Startup,
    pub test: TestSettings,
    /// The packager's own defaults for new packages, as `PackageDefaults` in
    /// adtwrap-workspace; read by key and changed by patch.
    pub package_defaults: serde_json::Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default)]
pub struct Startup {
    pub reopen_last: bool,
}

impl Default for Startup {
    fn default() -> Self {
        Self { reopen_last: true }
    }
}

/// What a test run starts with; see `TestDefaults` in adtwrap-workspace.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct TestSettings {
    pub place: String,
    pub sequence: String,
    pub mode: String,
    pub network: bool,
    pub footprint: bool,
    pub checks: Vec<String>,
    pub keep_open: bool,
}

impl Default for TestSettings {
    fn default() -> Self {
        Self {
            place: "sandbox".into(),
            sequence: "Install,Uninstall".into(),
            mode: "Silent".into(),
            network: false,
            footprint: true,
            checks: Vec::new(),
            keep_open: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CompanyRef {
    pub name: String,
    pub root: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Features {
    pub intune: bool,
    pub sccm: bool,
    pub workspaceone: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Paths {
    pub psadt_cache: Option<String>,
    pub sandbox: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Psadt {
    pub source: String,
    pub default_version: String,
    pub check_for_updates: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct SandboxSettings {
    pub memory_mb: u32,
    pub smart_app_control_off: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: String,
    pub editor_font: String,
    pub editor_font_size: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CompanyView {
    pub name: String,
    pub root: String,
    pub config: serde_json::Value,
    pub templates: Vec<String>,
    #[serde(default)]
    pub template_info: Vec<TemplateEntry>,
    /// `company.toml` still has defaults that now belong in a template.
    #[serde(default)]
    pub legacy_defaults: bool,
    #[serde(default)]
    pub pfx_password_set: bool,
    /// Whether this packager may change the company's settings and templates: the folder's
    /// permissions decide.
    #[serde(default = "yes")]
    pub writable: bool,
    /// They cannot be changed because `.adtwrap` is a link.
    #[serde(default)]
    pub linked: bool,
    /// Why the templates could not be listed (the share is away), when they could not.
    #[serde(default)]
    pub templates_problem: Option<String>,
}

impl CompanyView {
    /// What the company has decided for everyone, read from its `config`.
    pub fn choices(&self) -> CompanyChoices {
        CompanyChoices::deserialize(&self.config).unwrap_or_default()
    }
}

/// What a company decides for every packager in company.toml: what it is called in
/// adtwrap, the deployment tools it uses and its toolkit version. What it leaves unset
/// stays each packager's own choice.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct CompanyChoices {
    pub name: Option<String>,
    pub features: CompanyFeatures,
    pub psadt_version: Option<String>,
}

impl CompanyChoices {
    /// The toolkit version the company builds with, when it has set one.
    pub fn psadt(&self) -> Option<&str> {
        self.psadt_version
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
    }
}

/// The deployment tools a company has decided on: on, off, or each packager's choice.
#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct CompanyFeatures {
    pub intune: Option<bool>,
    pub sccm: Option<bool>,
    pub workspaceone: Option<bool>,
}

impl CompanyFeatures {
    /// The company's choice for the tool `key` (`intune`, `sccm`, `workspaceone`).
    pub fn get(&self, key: &str) -> Option<bool> {
        match key {
            "intune" => self.intune,
            "sccm" => self.sccm,
            _ => self.workspaceone,
        }
    }

    /// `own` with what the company has decided laid over it.
    pub fn over(&self, own: Features) -> Features {
        Features {
            intune: self.intune.unwrap_or(own.intune),
            sccm: self.sccm.unwrap_or(own.sccm),
            workspaceone: self.workspaceone.unwrap_or(own.workspaceone),
        }
    }
}

impl Features {
    /// The packager's choice for the tool `key` (`intune`, `sccm`, `workspaceone`).
    pub fn get(&self, key: &str) -> bool {
        match key {
            "intune" => self.intune,
            "sccm" => self.sccm,
            _ => self.workspaceone,
        }
    }
}

fn yes() -> bool {
    true
}

/// A company folder found in a shared folder (`companies_discover`, `companies_pending`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FoundCompany {
    /// The name it has in its own settings, which everyone who adds it gets.
    pub name: String,
    /// Its folder, as the window shows it.
    pub root_text: String,
    pub templates: usize,
    pub writable: bool,
    /// Its settings cannot be changed because `.adtwrap` is a link.
    pub linked: bool,
    /// Why its settings cannot be read; it cannot be added then.
    pub problem: Option<String>,
    /// The name it is added under here, when it is added already.
    pub added: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TemplateEntry {
    pub name: String,
    pub description: Option<String>,
    pub is_default: bool,
}

/// A template as the Templates tab edits it (`template_get`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TemplateView {
    pub name: String,
    pub dir: String,
    pub settings: adtwrap_types::TemplateSettings,
    pub files: Vec<String>,
    pub problems: Vec<(String, String)>,
    pub images: std::collections::BTreeMap<String, String>,
    pub has_script: bool,
    /// The mark of the template's script as read with it, for a removal before the editor
    /// is opened.
    #[serde(default)]
    pub script_mark: String,
    /// The mark of the settings as read; a save names it, and is refused when someone else
    /// has saved the template since.
    #[serde(default)]
    pub version: String,
}

/// A company's or a template's extension module (`extensions_get`, `extensions_save`),
/// as the function list reads it; the editor reads its text and mark itself.
#[derive(Debug, Clone, Deserialize)]
pub struct ExtensionsView {
    pub mark: String,
    /// The functions in it, as steps offer them.
    #[serde(default)]
    pub functions: Vec<adtwrap_types::CommandInfo>,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Entry {
    pub vendor: String,
    pub app: String,
    pub version: String,
    pub status: String,
    pub built: Option<String>,
    pub packager: Option<String>,
    #[serde(default)]
    pub warnings: u32,
    pub changed: Option<String>,
    /// How the last test went: `passed`, `left_behind` or `failed`; none before the first.
    #[serde(default)]
    pub tested: Option<String>,
    /// When it was last published.
    #[serde(default)]
    pub published: Option<String>,
}

/// How the package index on screen was read, or is being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexRead {
    /// `index.json` as it is.
    Index,
    /// The index brought in line with the folders by listing them.
    Check,
    /// Every package read again (Rescan, or no index yet).
    Full,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct IndexView {
    pub company: String,
    pub root: String,
    pub entries: Vec<Entry>,
    pub apps: usize,
    pub ms: u64,
    pub cached: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LockInfo {
    pub user: String,
    pub machine: String,
    pub since: String,
}

impl LockInfo {
    /// When it was taken, to the minute: `2026-11-18 20:00` from the stored RFC 3339 time.
    pub fn since_short(&self) -> String {
        let s = self.since.get(..16).unwrap_or(&self.since);
        s.replace('T', " ")
    }
}

/// The `lock-lost` event: someone took over the package this window had open.
#[derive(Debug, Clone, Deserialize)]
pub struct LockLost {
    pub project_dir: String,
    pub held_by: Option<LockInfo>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PackageView {
    pub dir: String,
    pub project_dir: String,
    pub entry: Entry,
    pub icon: Option<String>,
    pub revision: Option<String>,
    pub handover: Option<String>,
    pub lock: Option<LockInfo>,
    pub lock_is_mine: bool,
    /// The lock was not refreshed for so long that the package counts as left open; a
    /// normal open takes it.
    #[serde(default)]
    pub lock_is_stale: bool,
    pub documentation: Vec<String>,
    pub documentation_dir: String,
    pub project: Vec<String>,
    pub release: Vec<String>,
    pub versions: Vec<String>,
    /// The architectures it installs for: its own and its variants'.
    #[serde(default)]
    pub archs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DocView {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub text: Option<String>,
    pub image: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct OpenView {
    pub project_dir: String,
    pub project: Project,
    pub read_only: bool,
    pub held_by: Option<LockInfo>,
    pub files: Vec<String>,
    pub icon: Option<String>,
    pub notes: String,
    pub changelog: Option<String>,
    pub documentation: Vec<String>,
    pub documentation_dir: String,
    pub company: String,
    #[serde(default)]
    pub last_step: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Span {
    pub id: String,
    pub start: usize,
    pub end: usize,
}

/// Lines written from one field, keyed as `validate.rs` names it (`app.vendor`,
/// `install[3].params.Path`). 1-based and inclusive, like [`Span`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FieldSpan {
    pub key: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Script {
    pub text: String,
    pub spans: Vec<Span>,
    #[serde(default)]
    pub fields: Vec<FieldSpan>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Preview {
    pub script: Option<Script>,
    pub note: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
    pub psadt_version: String,
    pub template: String,
    /// The other files a build writes: detection scripts, config.psd1, strings,
    /// README-DEPLOY.md.
    #[serde(default)]
    pub files: Vec<PreviewFile>,
}

/// One of [`Preview::files`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PreviewFile {
    /// `detect`, `detect-ws1`, `config`, `strings` or `readme`; see `files.rs`.
    pub role: String,
    pub name: String,
    pub text: String,
    #[serde(default)]
    pub fields: Vec<FieldSpan>,
}

impl Preview {
    /// The text and field spans of the file in `role`, the script included.
    pub fn file(&self, role: &str) -> Option<(&str, &[FieldSpan])> {
        if role == crate::files::SCRIPT {
            return self
                .script
                .as_ref()
                .map(|s| (s.text.as_str(), s.fields.as_slice()));
        }
        self.files
            .iter()
            .find(|f| f.role == role)
            .map(|f| (f.text.as_str(), f.fields.as_slice()))
    }

    /// Whether the preview has the file in `role`. The script tab is always there, with
    /// the reason when there is no script.
    pub fn has(&self, role: &str) -> bool {
        role == crate::files::SCRIPT || self.files.iter().any(|f| f.role == role)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct BuildReport {
    pub release: String,
    pub package_name: String,
    pub psadt_version: String,
    pub psadt_source: String,
    pub template: String,
    pub warnings: Vec<Diagnostic>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Signature {
    pub valid: bool,
    pub signer: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct InstallerInfo {
    pub kind: String,
    pub file_name: String,
    pub size: u64,
    pub framework: Option<serde_json::Value>,
    pub signature: Option<Signature>,
    pub template: Option<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct InspectView {
    pub path: String,
    pub info: InstallerInfo,
    pub vendor: String,
    pub name: String,
    pub version: String,
    pub arch: Arch,
    pub lang: String,
    pub provenance: BTreeMap<String, String>,
    pub missing: Vec<String>,
    pub icon: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct NewPackage {
    pub project_dir: String,
    pub vendor: String,
    pub app: String,
    pub version: String,
    pub notes: Vec<String>,
}

#[derive(Serialize)]
pub struct NewReq {
    pub installer: Option<String>,
    pub vendor: String,
    pub name: String,
    pub version: String,
    pub arch: Arch,
    pub lang: String,
    pub template: Option<String>,
    pub install_as: Option<adtwrap_types::InstallAs>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TestRun {
    pub when: String,
    pub place: String,
    pub kind: String,
    pub mode: String,
    pub exit_code: i64,
    pub detection: String,
    #[serde(default)]
    pub seconds: Option<f64>,
    #[serde(default)]
    pub footprint: Option<adtwrap_types::footprint::Footprint>,
    #[serde(default)]
    pub check: Option<CheckResult>,
    /// Relative to the package's Documentation folder.
    #[serde(default)]
    pub screenshot: Option<String>,
    #[serde(default)]
    pub suggestions: Vec<adtwrap_types::footprint::DetectionSuggestion>,
    #[serde(default)]
    pub uninstall_entries: Vec<adtwrap_types::footprint::UninstallEntry>,
    /// The run's logs zipped, relative to the package's Documentation folder.
    #[serde(default)]
    pub logs: Option<String>,
}

/// Cleanup the last sandbox uninstall that left something behind suggests.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Cleanup {
    pub when: String,
    pub suggestions: Vec<CleanupSuggestion>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CleanupSuggestion {
    pub title: String,
    pub action: adtwrap_types::Action,
    pub code: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CheckResult {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

/// A Windows Sandbox session kept open between steps.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SessionInfo {
    pub sandbox: SessionSandbox,
    pub project_dir: String,
    pub package: String,
    #[serde(default)]
    pub previous: Option<String>,
    pub footprint: bool,
    pub when: String,
    pub alive: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SessionSandbox {
    pub id: String,
    pub steps: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TestInfo {
    pub sandbox: bool,
    pub runs: Vec<TestRun>,
    #[serde(default)]
    pub built_versions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Snippet {
    pub title: String,
    #[serde(default)]
    pub group: String,
    #[serde(flatten)]
    pub action: adtwrap_types::Action,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Snippets {
    pub snippets: Vec<Snippet>,
    pub problems: Vec<String>,
}

/// `reg_to_powershell`: the PowerShell for a `.reg` file, and with the mode `per-user` its
/// HKCU part as values for the per-user part.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RegImport {
    pub script: String,
    #[serde(default)]
    pub per_user: Vec<adtwrap_types::PerUserValue>,
}

/// `built_files`: the files of the preview as the last build wrote them.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct BuiltFiles {
    /// When the release was built, `2026-12-03 14:02`; `None` when it never was.
    pub built_at: Option<String>,
    pub files: Vec<BuiltFile>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct BuiltFile {
    pub role: String,
    pub name: String,
    /// `None` when the release has no such file.
    pub text: Option<String>,
}

/// `publish_info`: what the last build wrote for the deployment tools, and whether it is
/// still the project as it is.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PublishInfo {
    /// Whether the build made an Intune package.
    pub intunewin: bool,
    /// Whether the build made Publish-SCCM.ps1.
    pub sccm_script: bool,
    pub workspaceone: Option<Ws1Files>,
    pub console: bool,
    /// `yyyy-MM-dd HH:mm`, as test runs are dated.
    #[serde(default)]
    pub built_at: Option<String>,
    #[serde(default)]
    pub release_current: Option<bool>,
    #[serde(default)]
    pub intune_values: Vec<IntuneValue>,
    /// The same for Configuration Manager, as Publish-SCCM.ps1 makes the application.
    #[serde(default)]
    pub sccm_values: Vec<IntuneValue>,
    #[serde(default)]
    pub sccm_folder: Option<String>,
    #[serde(default)]
    pub sccm_dp_groups: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Ws1Files {
    pub zip: String,
    pub detect_script: String,
    /// Whether the detection script is the one adtwrap generates for the project now.
    #[serde(default)]
    pub detect_current: bool,
}

/// `ws1_upload`'s answer: the checked files, in a folder of the user's own.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Ws1Upload {
    pub zip: String,
    pub detect_script: String,
}

/// `intune_upload`'s answer: the checked files, in a folder of the user's own.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct IntuneUpload {
    pub intunewin: String,
    pub detect_script: String,
}

/// One value to enter in the Intune admin center.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct IntuneValue {
    pub page: String,
    pub label: String,
    pub value: String,
}

/// `intune_status`: whether the package's company can publish to Intune, and who is
/// signed in.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct IntuneStatus {
    pub problem: Option<String>,
    pub account: Option<String>,
    pub previous: Option<IntunePrevious>,
    /// The Intune app this version was published as.
    pub published: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct IntunePrevious {
    pub version: String,
    pub app_id: String,
}

/// `publish_intune`'s answer.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct IntuneOutcome {
    pub app_id: String,
    pub url: String,
    pub superseded: Option<IntunePrevious>,
    pub warnings: Vec<String>,
}

/// `intune_company_status`'s answer: whether the company can sign in, and who is.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct IntuneSignIn {
    pub problem: Option<String>,
    pub account: Option<String>,
}

/// A line of the `build-log`, `test-log` and `publish-log` events, with the package it is
/// about.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LogLine {
    pub project_dir: String,
    pub line: String,
}

/// The `intune-progress` event.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct UploadProgress {
    pub done: u64,
    pub total: u64,
}

/// The content of an application on its distribution points (`sccm_status`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct ContentStatus {
    pub targeted: i64,
    pub success: i64,
    pub in_progress: i64,
    pub errors: i64,
    pub unknown: i64,
}

/// A deployment of an application, as the site last summarized it (`sccm_status`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct DeploymentStatus {
    pub collection: String,
    pub required: bool,
    pub summarized: bool,
    pub targeted: i64,
    pub success: i64,
    pub in_progress: i64,
    pub errors: i64,
    pub unknown: i64,
    pub other: i64,
}

/// How the package's application stands in the site (`sccm_status`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct SccmStatus {
    pub found: bool,
    pub content: Option<ContentStatus>,
    pub deployments: Vec<DeploymentStatus>,
}
