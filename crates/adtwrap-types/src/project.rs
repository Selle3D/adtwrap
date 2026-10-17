//! The project model: the shape of `Project\adtwrap.toml`.
//!
//! Every section has defaults, so a minimal project file only needs `[app]` with
//! vendor, name and version. Keys are snake_case except under `[config]`, which mirrors
//! `config.psd1` one to one (`[config.Toolkit] CompanyName = ...`).

use std::collections::BTreeMap;

pub use indexmap::IndexMap;

use serde::{Deserialize, Serialize};

pub const PROJECT_FILE: &str = "adtwrap.toml";
pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    #[serde(default = "schema")]
    pub schema: u32,
    pub app: App,
    #[serde(default)]
    pub deployment: Deployment,
    #[serde(default, skip_serializing_if = "Portal::is_empty")]
    pub portal: Portal,
    #[serde(default)]
    pub behaviour: Behaviour,
    /// Overrides for `Config\config.psd1`, keyed by section then key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub config: BTreeMap<String, BTreeMap<String, ParamValue>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub install: Vec<Action>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uninstall: Vec<Action>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repair: Vec<Action>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detection: Vec<DetectionRule>,
    /// Earlier versions removed before the install steps run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upgrade: Vec<UpgradeRule>,
    #[serde(default, skip_serializing_if = "TestConfig::is_empty")]
    pub test: TestConfig,
}

fn schema() -> u32 {
    SCHEMA
}

impl Project {
    pub fn new(app: App) -> Self {
        Self {
            schema: SCHEMA,
            app,
            deployment: Deployment::default(),
            portal: Portal::default(),
            behaviour: Behaviour::default(),
            config: BTreeMap::new(),
            source: None,
            template: None,
            install: Vec::new(),
            uninstall: Vec::new(),
            repair: Vec::new(),
            detection: Vec::new(),
            upgrade: Vec::new(),
            test: TestConfig::default(),
        }
    }

    pub fn actions(&self, kind: DeploymentKind) -> &[Action] {
        match kind {
            DeploymentKind::Install => &self.install,
            DeploymentKind::Uninstall => &self.uninstall,
            DeploymentKind::Repair => &self.repair,
        }
    }

    pub fn actions_mut(&mut self, kind: DeploymentKind) -> &mut Vec<Action> {
        match kind {
            DeploymentKind::Install => &mut self.install,
            DeploymentKind::Uninstall => &mut self.uninstall,
            DeploymentKind::Repair => &mut self.repair,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeploymentKind {
    Install,
    Uninstall,
    Repair,
}

impl DeploymentKind {
    pub const ALL: [DeploymentKind; 3] = [Self::Install, Self::Uninstall, Self::Repair];

    /// `Install`, `Uninstall` or `Repair`, as PSADT spells the deployment type.
    pub fn psadt(self) -> &'static str {
        match self {
            Self::Install => "Install",
            Self::Uninstall => "Uninstall",
            Self::Repair => "Repair",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Uninstall => "uninstall",
            Self::Repair => "repair",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Arch {
    X86,
    #[default]
    X64,
    Arm64,
}

impl Arch {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::X86 => "x86",
            Self::X64 => "x64",
            Self::Arm64 => "arm64",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct App {
    pub vendor: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub arch: Arch,
    #[serde(default = "default_lang")]
    pub lang: String,
    #[serde(default = "default_revision")]
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Application icon, relative to the project folder (normally `Assets/AppIcon.png`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default = "default_script_version")]
    pub script_version: String,
}

fn default_lang() -> String {
    "EN".into()
}
fn default_revision() -> String {
    "01".into()
}
fn default_script_version() -> String {
    "1.0.0".into()
}

impl App {
    pub fn new(
        vendor: impl Into<String>,
        name: impl Into<String>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            vendor: vendor.into(),
            name: name.into(),
            version: version.into(),
            arch: Arch::default(),
            lang: default_lang(),
            revision: default_revision(),
            author: None,
            description: None,
            icon: None,
            script_version: default_script_version(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeployMode {
    #[default]
    Auto,
    Interactive,
    NonInteractive,
    Silent,
}

impl DeployMode {
    pub fn psadt(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Interactive => "Interactive",
            Self::NonInteractive => "NonInteractive",
            Self::Silent => "Silent",
        }
    }
}

/// Who a package installs for: the machine, as SYSTEM (how Intune and SCCM run it unless told
/// otherwise), or the signed-in user, in that user's context (Intune "Install behavior:
/// User", SCCM "Install for user"), for installers that only install per user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallAs {
    #[default]
    System,
    User,
}

impl InstallAs {
    pub fn is_system(&self) -> bool {
        *self == Self::System
    }
}

/// Session-level switches. Each maps onto an `Open-ADTSession` parameter carried in
/// `$adtSession`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Deployment {
    /// Default deploy mode written into the script; the command line still overrides it.
    pub deploy_mode: DeployMode,
    /// The machine (SYSTEM) or the signed-in user.
    #[serde(skip_serializing_if = "InstallAs::is_system")]
    pub install_as: InstallAs,
    pub require_admin: bool,
    /// Report 3010 as success (`SuppressRebootPassThru`).
    pub suppress_reboot_exit_code: bool,
    /// Switch to Silent while Windows setup (OOBE) runs. Off writes `NoOobeDetection`.
    pub oobe_detection: bool,
    /// In Auto mode, detect whether a UI can be shown. Off writes `NoSessionDetection`.
    pub session_detection: bool,
    pub terminal_server_mode: bool,
    /// Mount the first WIM in `Files` (`ForceWimDetection`).
    pub mount_wim: bool,
    pub success_exit_codes: Vec<i64>,
    pub reboot_exit_codes: Vec<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install_title: Option<String>,
}

impl Default for Deployment {
    fn default() -> Self {
        Self {
            deploy_mode: DeployMode::Auto,
            install_as: InstallAs::System,
            require_admin: true,
            suppress_reboot_exit_code: false,
            oobe_detection: true,
            session_detection: true,
            terminal_server_mode: false,
            mount_wim: false,
            success_exit_codes: vec![0],
            reboot_exit_codes: vec![1641, 3010],
            install_name: None,
            install_title: None,
        }
    }
}

/// How the package is tested.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TestConfig {
    /// Footprint entries that may stay after an uninstall or are not the package's doing,
    /// in addition to the company's list: patterns as in `.adtwrap\footprint-ignore.txt`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ignore: Vec<String>,
}

impl TestConfig {
    pub fn is_empty(&self) -> bool {
        self.ignore.is_empty()
    }
}

/// Company Portal / Intune metadata. Only used when Intune is enabled.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Portal {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub information_url: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

impl Portal {
    pub fn is_empty(&self) -> bool {
        self.information_url.is_none() && self.categories.is_empty() && self.notes.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProcessToClose {
    Name(String),
    Described { name: String, description: String },
}

impl ProcessToClose {
    pub fn name(&self) -> &str {
        match self {
            Self::Name(n) => n,
            Self::Described { name, .. } => name,
        }
    }

    pub fn description(&self) -> Option<&str> {
        match self {
            Self::Name(_) => None,
            Self::Described { description, .. } => Some(description),
        }
    }
}

/// What the user sees: the welcome dialog, deferral, progress and the end of the run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Behaviour {
    pub processes_to_close: Vec<ProcessToClose>,
    pub show_welcome: bool,
    pub allow_defer: bool,
    pub defer_times: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defer_days: Option<u32>,
    pub close_countdown: u32,
    pub persist_prompt: bool,
    pub check_disk_space: bool,
    pub minimize_windows: bool,
    pub block_execution: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_message: Option<String>,
    pub show_progress: bool,
    pub show_completion: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_message: Option<String>,
    pub restart_prompt: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart_countdown: Option<u32>,
}

impl Default for Behaviour {
    fn default() -> Self {
        Self {
            processes_to_close: Vec::new(),
            show_welcome: true,
            allow_defer: true,
            defer_times: 3,
            defer_days: None,
            close_countdown: 60,
            persist_prompt: true,
            check_disk_space: true,
            minimize_windows: false,
            block_execution: false,
            custom_message: None,
            show_progress: true,
            show_completion: false,
            completion_message: None,
            restart_prompt: false,
            restart_countdown: None,
        }
    }
}

/// What adtwrap read from the installer, kept for the packaging report.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SourceInfo {
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub framework: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upgrade_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signer: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Pre,
    #[default]
    Main,
    Post,
}

impl Phase {
    pub const ALL: [Phase; 3] = [Self::Pre, Self::Main, Self::Post];
}

/// A parameter value as it appears in TOML. Rendered as a PowerShell literal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ParamValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Vec<ParamValue>),
}

impl From<&str> for ParamValue {
    fn from(s: &str) -> Self {
        Self::String(s.to_string())
    }
}

impl From<String> for ParamValue {
    fn from(s: String) -> Self {
        Self::String(s)
    }
}

impl From<bool> for ParamValue {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}

impl From<i64> for ParamValue {
    fn from(i: i64) -> Self {
        Self::Int(i)
    }
}

impl ParamValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }
}

/// One step in a deployment: a PSADT command with parameters, or inline PowerShell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Action {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub phase: Phase,
    #[serde(skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub continue_on_error: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Parameters in the order they are written, which is the order they are rendered.
    #[serde(skip_serializing_if = "IndexMap::is_empty")]
    pub params: IndexMap<String, ParamValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
}

impl Default for Action {
    fn default() -> Self {
        Self {
            description: None,
            phase: Phase::Main,
            enabled: true,
            condition: None,
            continue_on_error: false,
            command: None,
            params: IndexMap::new(),
            script: None,
        }
    }
}

fn is_true(b: &bool) -> bool {
    *b
}
fn is_false(b: &bool) -> bool {
    !*b
}

impl Action {
    pub fn command(phase: Phase, command: &str, description: &str) -> Self {
        Self {
            description: Some(description.to_string()),
            phase,
            command: Some(command.to_string()),
            ..Self::default()
        }
    }

    pub fn with(mut self, name: &str, value: impl Into<ParamValue>) -> Self {
        self.params.insert(name.to_string(), value.into());
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VersionOp {
    Equals,
    NotEquals,
    GreaterThan,
    #[default]
    GreaterThanOrEqual,
    LessThan,
    LessThanOrEqual,
}

impl VersionOp {
    /// The PowerShell comparison operator for `[version]` values.
    pub fn powershell(self) -> &'static str {
        match self {
            Self::Equals => "-eq",
            Self::NotEquals => "-ne",
            Self::GreaterThan => "-gt",
            Self::GreaterThanOrEqual => "-ge",
            Self::LessThan => "-lt",
            Self::LessThanOrEqual => "-le",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Equals => "equals",
            Self::NotEquals => "not equal to",
            Self::GreaterThan => "greater than",
            Self::GreaterThanOrEqual => "greater than or equal to",
            Self::LessThan => "less than",
            Self::LessThanOrEqual => "less than or equal to",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RegistryCheck {
    #[default]
    Exists,
    NotExists,
    StringEquals,
    StringNotEquals,
    Version(VersionOp),
    Integer(VersionOp),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileCheck {
    #[default]
    Exists,
    Version(VersionOp),
    SizeMb(VersionOp),
    Modified(VersionOp),
    Created(VersionOp),
}

/// How a deployment tool decides the application is installed. Written to
/// `Release\Detection`; it does not change the deployment script.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum DetectionRule {
    Msi {
        product_code: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<String>,
        #[serde(default)]
        op: VersionOp,
    },
    Registry {
        #[serde(default = "hklm")]
        hive: String,
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(default)]
        check: RegistryCheck,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        wow6432: bool,
    },
    File {
        path: String,
        #[serde(default)]
        file: String,
        #[serde(default)]
        check: FileCheck,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        wow6432: bool,
    },
    Script {
        script: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NameMatch {
    #[default]
    Contains,
    Exact,
    Wildcard,
    Regex,
}

impl NameMatch {
    pub fn psadt(self) -> &'static str {
        match self {
            Self::Contains => "Contains",
            Self::Exact => "Exact",
            Self::Wildcard => "Wildcard",
            Self::Regex => "Regex",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApplicationType {
    #[default]
    All,
    Msi,
    Exe,
}

impl ApplicationType {
    pub fn psadt(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Msi => "MSI",
            Self::Exe => "EXE",
        }
    }
}

/// An earlier version to remove before installing, with `Uninstall-ADTApplication`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum UpgradeRule {
    /// One MSI product by its code.
    ProductCode {
        product_code: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
    },
    /// Every installed application whose display name matches.
    Name {
        name: String,
        #[serde(default)]
        name_match: NameMatch,
        #[serde(default)]
        application_type: ApplicationType,
        /// Only versions below this one (the version being installed, usually).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        older_than: Option<String>,
        /// Arguments for an EXE uninstaller, e.g. `/S`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exe_arguments: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
    },
}

fn hklm() -> String {
    "HKLM".into()
}

impl DetectionRule {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Msi { .. } => "msi",
            Self::Registry { .. } => "registry",
            Self::File { .. } => "file",
            Self::Script { .. } => "script",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_project_takes_defaults() {
        let p: Project = toml::from_str(
            r#"
            [app]
            vendor = "Igor Pavlov"
            name = "7-Zip"
            version = "24.09"
            "#,
        )
        .unwrap();
        assert_eq!(p.app.arch, Arch::X64);
        assert_eq!(p.app.lang, "EN");
        assert_eq!(p.deployment.reboot_exit_codes, vec![1641, 3010]);
        assert!(p.behaviour.show_welcome);
        assert!(p.install.is_empty());
    }

    #[test]
    fn actions_and_detection_round_trip() {
        let src = r#"
            [app]
            vendor = "V"
            name = "N"
            version = "1"

            [config.Toolkit]
            CompanyName = "Contoso"

            [[install]]
            command = "Start-ADTMsiProcess"
            [install.params]
            Action = "Install"
            FilePath = "app.msi"
            AdditionalArgumentList = ["ALLUSERS=1"]

            [[install]]
            phase = "post"
            enabled = false
            script = "Write-ADTLogEntry 'done'"

            [[detection]]
            type = "msi"
            product_code = "{1}"
            version = "1.0"
            op = "greater-than-or-equal"

            [[detection]]
            type = "registry"
            key = 'SOFTWARE\Vendor'
            check = { version = "less-than" }
        "#;
        let p: Project = toml::from_str(src).unwrap();
        assert_eq!(p.install.len(), 2);
        assert_eq!(
            p.install[0].params["AdditionalArgumentList"],
            ParamValue::Array(vec!["ALLUSERS=1".into()])
        );
        assert!(!p.install[1].enabled);
        assert!(
            p.install[0].enabled,
            "actions are enabled unless they say otherwise"
        );
        assert!(matches!(
            p.detection[1],
            DetectionRule::Registry {
                check: RegistryCheck::Version(VersionOp::LessThan),
                ..
            }
        ));
        let again: Project = toml::from_str(&toml::to_string(&p).unwrap()).unwrap();
        assert_eq!(p, again);
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let err = toml::from_str::<Project>("[app]\nvendor='a'\nname='b'\nversion='c'\nnmae='x'\n")
            .unwrap_err();
        assert!(err.to_string().contains("nmae"));
    }

    #[test]
    fn process_to_close_accepts_both_forms() {
        let b: Behaviour =
            toml::from_str(r#"processes_to_close = ["a", { name = "b", description = "Bee" }]"#)
                .unwrap();
        assert_eq!(b.processes_to_close[0].name(), "a");
        assert_eq!(b.processes_to_close[1].description(), Some("Bee"));
    }
}
