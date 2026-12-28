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
    /// How Intune delivers the app beyond what the package itself says.
    #[serde(default, skip_serializing_if = "IntuneDelivery::is_empty")]
    pub intune: IntuneDelivery,
    /// How Configuration Manager delivers the app: the deployment type's settings.
    #[serde(default, skip_serializing_if = "ConfigMgrDelivery::is_empty")]
    pub configmgr: ConfigMgrDelivery,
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
    /// What a device must have, for every deployment tool.
    #[serde(default, skip_serializing_if = "Requirements::is_empty")]
    pub requirements: Requirements,
    /// Apps that must be on the device first, for every deployment tool.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<Dependency>,
    /// Runtimes the app needs, installed by the package itself where they are missing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prerequisites: Vec<Prerequisite>,
    /// Installers for one architecture or language each, in the same package. A step names
    /// the variant it belongs to; a variant's detection rules count only where it applies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<Variant>,
    /// Earlier versions removed before the install steps run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upgrade: Vec<UpgradeRule>,
    /// Settings and an installer for each user, applied through Active Setup.
    #[serde(default, skip_serializing_if = "PerUser::is_empty")]
    pub per_user: PerUser,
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
            intune: IntuneDelivery::default(),
            configmgr: ConfigMgrDelivery::default(),
            behaviour: Behaviour::default(),
            config: BTreeMap::new(),
            source: None,
            template: None,
            install: Vec::new(),
            uninstall: Vec::new(),
            repair: Vec::new(),
            detection: Vec::new(),
            variants: Vec::new(),
            requirements: Requirements::default(),
            dependencies: Vec::new(),
            prerequisites: Vec::new(),
            upgrade: Vec::new(),
            per_user: PerUser::default(),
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
    /// Restart codes the deployment tools treat as a hard restart; the other restart codes
    /// are soft. Each is a restart code too.
    pub hard_reboot_exit_codes: Vec<i64>,
    /// Codes the deployment tools try again later: the install did not run (another
    /// install was busy, the user deferred).
    pub retry_exit_codes: Vec<i64>,
    /// Codes named as failures for the deployment tools; a code in no list fails anyway.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failure_exit_codes: Vec<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install_title: Option<String>,
}

/// What a return code means to the deployment tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReturnCodeKind {
    Success,
    SoftReboot,
    HardReboot,
    Retry,
    Failed,
}

impl ReturnCodeKind {
    /// As the Intune admin center shows it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Success => "Success",
            Self::SoftReboot => "Soft reboot",
            Self::HardReboot => "Hard reboot",
            Self::Retry => "Retry",
            Self::Failed => "Failed",
        }
    }
}

impl Deployment {
    /// Every return code the package names, each with what it means, in the order the
    /// lists give them: success, restarts, retries, failures. A code named twice keeps its
    /// first meaning.
    pub fn return_codes(&self) -> Vec<(i64, ReturnCodeKind)> {
        let restart = |c: &i64| {
            if self.hard_reboot_exit_codes.contains(c) {
                ReturnCodeKind::HardReboot
            } else {
                ReturnCodeKind::SoftReboot
            }
        };
        let all = self
            .success_exit_codes
            .iter()
            .map(|c| (*c, ReturnCodeKind::Success))
            .chain(self.reboot_exit_codes.iter().map(|c| (*c, restart(c))))
            .chain(
                self.retry_exit_codes
                    .iter()
                    .map(|c| (*c, ReturnCodeKind::Retry)),
            )
            .chain(
                self.failure_exit_codes
                    .iter()
                    .map(|c| (*c, ReturnCodeKind::Failed)),
            );
        let mut out: Vec<(i64, ReturnCodeKind)> = Vec::new();
        for (code, kind) in all {
            if !out.iter().any(|(c, _)| *c == code) {
                out.push((code, kind));
            }
        }
        out
    }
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
            hard_reboot_exit_codes: vec![1641],
            retry_exit_codes: vec![1618, 1602],
            failure_exit_codes: Vec::new(),
            install_name: None,
            install_title: None,
        }
    }
}

/// What every user gets in their own profile: registry values under HKCU, files in the
/// profile folders, and an installer that only installs per user. A deployment running as
/// SYSTEM cannot write these as the user, so Active Setup runs a script once for each user
/// at logon, as that user: the signed-in user at install, everyone else at their next logon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PerUser {
    /// The Active Setup key; empty takes the vendor and name, kept to `[A-Za-z0-9_.-]`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String,
    /// Remove what the script put in each profile at that user's next logon after the
    /// uninstall. Off leaves the users' data alone.
    pub cleanup_on_uninstall: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub registry: Vec<PerUserValue>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PerUserFile>,
    /// An installer that only installs per user, run for every user. Only for a package
    /// that installs as SYSTEM (Install for: Every user).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installer: Option<PerUserInstaller>,
}

impl Default for PerUser {
    fn default() -> Self {
        Self {
            key: String::new(),
            cleanup_on_uninstall: true,
            registry: Vec::new(),
            files: Vec::new(),
            installer: None,
        }
    }
}

impl PerUser {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether there is anything to do for each user.
    pub fn is_active(&self) -> bool {
        !self.registry.is_empty() || !self.files.is_empty() || self.installer.is_some()
    }

    /// The Active Setup key: [`PerUser::key`], or `Vendor_Name` when that is empty. The
    /// version is left out, so a newer package updates the same key and runs again.
    pub fn key_for(&self, app: &App) -> String {
        let raw = if self.key.trim().is_empty() {
            format!("{}_{}", app.vendor, app.name)
        } else {
            self.key.trim().to_string()
        };
        let mut out = String::with_capacity(raw.len());
        for c in raw.chars() {
            let c = if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            };
            if !(c == '_' && out.ends_with('_')) {
                out.push(c);
            }
        }
        let out = out.trim_matches('_');
        if out.is_empty() {
            "adtwrap".into()
        } else {
            out.to_string()
        }
    }

    /// The Active Setup version, from the application version and the revision: `24.09`
    /// revision `01` is `24,9,0,1`. The fourth part is the version's fourth part times 100
    /// plus the revision, so a rebuild with a new revision runs again for every user.
    /// `None` when either is not numbers.
    pub fn active_setup_version(app: &App) -> Option<String> {
        let parts: Vec<&str> = app.version.trim().split('.').collect();
        if parts.len() > 4 {
            return None;
        }
        let number = |s: &str| {
            let s = s.trim();
            (!s.is_empty() && s.len() <= 8 && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| s.parse::<u64>().ok())
                .flatten()
        };
        let mut v = parts
            .iter()
            .map(|p| number(p))
            .collect::<Option<Vec<u64>>>()?;
        v.resize(4, 0);
        let revision = number(&app.revision)?;
        v[3] = v[3].checked_mul(100)?.checked_add(revision)?;
        // Active Setup ignores a part of more than eight digits.
        if v[3] > 99_999_999 {
            return None;
        }
        Some(v.iter().map(u64::to_string).collect::<Vec<_>>().join(","))
    }
}

impl PerUserValue {
    /// An integer value, also written as text (`"8080"`, `"0x1f90"`).
    pub fn integer(&self) -> Option<i64> {
        match self.value.as_ref()? {
            ParamValue::Int(i) => Some(*i),
            ParamValue::String(s) => {
                let s = s.trim();
                match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                    Some(hex) => i64::from_str_radix(hex, 16).ok(),
                    None => s.parse().ok(),
                }
            }
            _ => None,
        }
    }

    /// Bytes, from a list of numbers or hex text such as `de,ad,be,ef` or `DE AD BE EF`.
    pub fn bytes(&self) -> Option<Vec<u8>> {
        match &self.value {
            None => Some(Vec::new()),
            Some(ParamValue::Array(items)) => items
                .iter()
                .map(|i| match i {
                    ParamValue::Int(n) => u8::try_from(*n).ok(),
                    ParamValue::String(s) => u8::from_str_radix(s.trim(), 16).ok(),
                    _ => None,
                })
                .collect(),
            Some(ParamValue::String(s)) => s
                .split([',', ' '])
                .map(str::trim)
                .filter(|b| !b.is_empty())
                .map(|b| u8::from_str_radix(b, 16).ok())
                .collect(),
            Some(_) => None,
        }
    }

    /// Why the value does not fit its type, if it does not.
    pub fn value_problem(&self) -> Option<&'static str> {
        if self.delete {
            return None;
        }
        match self.kind {
            RegistryType::DWord => match self.integer() {
                Some(n) if (0..=i64::from(u32::MAX)).contains(&n) => None,
                _ => Some("a DWord is a whole number from 0 to 4294967295"),
            },
            RegistryType::QWord => self
                .integer()
                .is_none()
                .then_some("a QWord is a whole number"),
            RegistryType::Binary => self
                .bytes()
                .is_none()
                .then_some("binary data is hex bytes such as de,ad,be,ef"),
            RegistryType::String | RegistryType::ExpandString => match &self.value {
                Some(ParamValue::Array(_)) => Some("a string value takes one string"),
                _ => None,
            },
            RegistryType::MultiString | RegistryType::Key => None,
        }
    }

    /// The key relative to HKCU, with an `HKCU\` or `HKEY_CURRENT_USER\` in front taken
    /// off. `None` when it names another hive.
    pub fn hkcu_key(&self) -> Option<String> {
        let k = self.key.trim().replace('/', "\\");
        let upper = k.to_ascii_uppercase();
        let mut rest = k.as_str();
        for prefix in ["HKEY_CURRENT_USER", "HKCU:", "HKCU"] {
            if upper == prefix || upper.starts_with(&format!("{prefix}\\")) {
                rest = &k[prefix.len()..];
                break;
            }
        }
        let rest = rest.trim_matches('\\');
        let first = rest.split('\\').next().unwrap_or("").to_ascii_uppercase();
        let other_hive = first.starts_with("HKEY_")
            || first.ends_with(':')
            || ["HKLM", "HKCR", "HKU", "HKCC"].contains(&first.as_str());
        (!other_hive).then(|| {
            rest.split('\\')
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\\")
        })
    }
}

/// The type of a value under HKCU. `Key` only creates the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RegistryType {
    #[default]
    String,
    ExpandString,
    MultiString,
    DWord,
    QWord,
    Binary,
    Key,
}

impl RegistryType {
    pub const ALL: [RegistryType; 7] = [
        Self::String,
        Self::ExpandString,
        Self::MultiString,
        Self::DWord,
        Self::QWord,
        Self::Binary,
        Self::Key,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::String => "String",
            Self::ExpandString => "ExpandString",
            Self::MultiString => "MultiString",
            Self::DWord => "DWord",
            Self::QWord => "QWord",
            Self::Binary => "Binary",
            Self::Key => "Key",
        }
    }
}

/// One registry value in each user's HKCU.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PerUserValue {
    /// Relative to HKCU, such as `Software\Contoso\App`.
    pub key: String,
    /// Empty is the key's default value. With `delete`, empty removes the whole key.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(rename = "type")]
    pub kind: RegistryType,
    /// A string for the string types, an integer for DWord and QWord, a list of strings
    /// for MultiString, a list of bytes or a hex string (`de,ad,be,ef`) for Binary.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<ParamValue>,
    /// Remove the value (or the key) instead of setting it.
    #[serde(skip_serializing_if = "is_false")]
    pub delete: bool,
}

impl Default for PerUserValue {
    fn default() -> Self {
        Self {
            key: String::new(),
            name: String::new(),
            kind: RegistryType::String,
            value: None,
            delete: false,
        }
    }
}

/// A folder in the user's profile that a file goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ProfileFolder {
    /// `%APPDATA%`, roaming.
    #[default]
    AppData,
    /// `%LOCALAPPDATA%`.
    LocalAppData,
    /// `%USERPROFILE%`.
    Profile,
    Desktop,
    Documents,
}

impl ProfileFolder {
    pub const ALL: [ProfileFolder; 5] = [
        Self::AppData,
        Self::LocalAppData,
        Self::Profile,
        Self::Desktop,
        Self::Documents,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::AppData => "AppData",
            Self::LocalAppData => "LocalAppData",
            Self::Profile => "Profile",
            Self::Desktop => "Desktop",
            Self::Documents => "Documents",
        }
    }
}

/// A file from `SupportFiles\PerUser` copied into each user's profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PerUserFile {
    /// Relative to `SupportFiles\PerUser`.
    pub source: String,
    pub base: ProfileFolder,
    /// The folder under `base`; empty is `base` itself. The file keeps its name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub destination: String,
    /// Replace a file the user already has. Off only puts the file there when it is missing.
    #[serde(skip_serializing_if = "is_true")]
    pub overwrite: bool,
}

impl Default for PerUserFile {
    fn default() -> Self {
        Self {
            source: String::new(),
            base: ProfileFolder::AppData,
            destination: String::new(),
            overwrite: true,
        }
    }
}

/// An installer from `Files` that installs per user, run as each user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PerUserInstaller {
    /// Relative to `Files`.
    pub file: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub arguments: String,
    pub success_exit_codes: Vec<i64>,
    /// The display name the installer registers under the user's Uninstall key, to find
    /// its uninstaller when the package is removed; empty takes the application name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub uninstall_name: String,
    /// Arguments added to the registered uninstall command, such as `/VERYSILENT`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub uninstall_arguments: String,
}

impl Default for PerUserInstaller {
    fn default() -> Self {
        Self {
            file: String::new(),
            arguments: String::new(),
            success_exit_codes: vec![0],
            uninstall_name: String::new(),
            uninstall_arguments: String::new(),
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

/// How Intune delivers the app: its requirements, the apps it depends on, how long the
/// install may take, the restart and how the app is detected. Nothing here assigns the app
/// to anyone: that is done in the Intune admin center.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct IntuneDelivery {
    /// How long Intune waits for the install, in minutes; Intune's default is 60.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_run_minutes: Option<u32>,
    /// What Intune does about a restart; by default it follows the return code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart: Option<IntuneRestart>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_free_disk_mb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_memory_mb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_processors: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_cpu_mhz: Option<u32>,
    /// Scripts a device must pass: each writes `True` when the device may have the app.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requirement_scripts: Vec<RequirementScript>,
    /// Apps that must be on the device first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<IntuneDependency>,
    /// Detection as Intune's own MSI, file and registry rules, readable in the admin center,
    /// when every rule can be one; otherwise, and by default, the detection script.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_detection: Option<bool>,
}

impl IntuneDelivery {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// What a device must have before the app is offered to it. Intune and Configuration
/// Manager both get these; Configuration Manager has no rule for the CPU speed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Requirements {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_free_disk_mb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_memory_mb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_processors: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_cpu_mhz: Option<u32>,
}

impl Requirements {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// An app that must be on the device first. `package` names another package of the
/// company, `Vendor\App` (its newest version) or `Vendor\App\Version`, which both tools
/// can find; `intune_app_id` and `configmgr_application` name it in one tool directly and
/// win over the package there.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dependency {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intune_app_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configmgr_application: Option<String>,
    /// Installed first when it is missing; off, the app only waits until it is there.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub auto_install: bool,
}

fn given(s: &Option<String>) -> Option<String> {
    s.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// The exit codes a prerequisite's installer ends with when it is in place: done, or a
/// newer version there already (1638). A restart code counts as well, as the package's own.
pub const PREREQUISITE_SUCCESS: [i32; 2] = [0, 1638];

/// Where a prerequisite's installer is kept, inside `Files`.
pub const PREREQUISITES_DIR: &str = "Prereqs";

/// Software the app needs on the computer first, such as a Visual C++ or .NET runtime: an
/// offline installer the package carries in `Files`, run before the install steps where
/// its detection rules do not find it. The package never removes it again: other apps may
/// need it too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Prerequisite {
    /// What it is, for the log and the documents, e.g. `Microsoft Visual C++ 2015-2022
    /// Redistributable (x64)`.
    pub name: String,
    /// The installer, an EXE or an MSI, relative to `Files`: `Prereqs\VC_redist.x64.exe`.
    pub file: String,
    /// What makes it install silently: an EXE's arguments, or properties an MSI gets
    /// beside the toolkit's own silent options.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arguments: Option<String>,
    /// Installed only on Windows of this architecture.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only_on: Option<VariantArch>,
    /// Installed only where this variant applies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    /// Exit codes of the installer that mean it is in place.
    #[serde(skip_serializing_if = "is_prerequisite_success")]
    pub success_exit_codes: Vec<i32>,
    /// Rules that all match when it is installed: checked before it is installed, so it is
    /// not installed again, and after, to be sure it is there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub detection: Vec<DetectionRule>,
}

impl Default for Prerequisite {
    fn default() -> Self {
        Self {
            name: String::new(),
            file: String::new(),
            arguments: None,
            only_on: None,
            variant: None,
            success_exit_codes: PREREQUISITE_SUCCESS.to_vec(),
            detection: Vec::new(),
        }
    }
}

fn is_prerequisite_success(codes: &[i32]) -> bool {
    codes == PREREQUISITE_SUCCESS
}

impl Prerequisite {
    /// Whether the installer is an MSI (by its name); otherwise it is an EXE.
    pub fn is_msi(&self) -> bool {
        self.file.trim().to_ascii_lowercase().ends_with(".msi")
    }

    /// The installer's file name, without the folders in `Files`.
    pub fn file_name(&self) -> &str {
        let f = self.file.trim();
        f.rsplit(['\\', '/']).next().unwrap_or(f)
    }

    /// Its arguments, when there are any.
    pub fn arguments(&self) -> Option<&str> {
        self.arguments
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
    }

    /// The variant it belongs to, by name, when it names one.
    pub fn variant_name(&self) -> Option<&str> {
        self.variant
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
    }

    /// Where it is installed, in the deployment script (the toolkit's variables). `None`
    /// when it is installed everywhere.
    pub fn deploy_condition(&self, project: &Project) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(a) = self.only_on {
            parts.push(format!("$envOSArchitecture -eq '{}'", a.os_architecture()));
        }
        if let Some(c) = self
            .variant_name()
            .and_then(|v| project.variant(v))
            .and_then(Variant::deploy_condition)
        {
            parts.push(c);
        }
        (!parts.is_empty()).then(|| parts.join(" -and "))
    }

    /// Where it is installed, in a script that runs without the toolkit.
    pub fn detect_condition(&self, project: &Project) -> Option<String> {
        let only_on = self.only_on.map(|a| Variant {
            arch: Some(a),
            ..Default::default()
        });
        let parts: Vec<String> = only_on
            .as_ref()
            .and_then(Variant::detect_condition)
            .into_iter()
            .chain(
                self.variant_name()
                    .and_then(|v| project.variant(v))
                    .and_then(Variant::detect_condition),
            )
            .collect();
        (!parts.is_empty()).then(|| parts.join(" -and "))
    }

    /// Where it is installed, for people: `on x64 Windows`, `where the variant x64
    /// applies`, both, or `on every computer`.
    pub fn describe_where(&self) -> String {
        let arch = self.only_on.map(|a| match a {
            VariantArch::X64 => "on x64 Windows",
            VariantArch::X86 => "on 32-bit Windows",
            VariantArch::Arm64 => "on Arm64 Windows",
        });
        match (arch, self.variant_name()) {
            (Some(a), Some(v)) => format!("{a}, where the variant `{v}` applies"),
            (Some(a), None) => a.to_string(),
            (None, Some(v)) => format!("where the variant `{v}` applies"),
            (None, None) => "on every computer".into(),
        }
    }
}

impl Dependency {
    pub fn package(&self) -> Option<String> {
        given(&self.package)
    }
    pub fn intune_app_id(&self) -> Option<String> {
        given(&self.intune_app_id)
    }
    pub fn configmgr_application(&self) -> Option<String> {
        given(&self.configmgr_application)
    }
}

impl Project {
    /// Intune's delivery with the shared requirements and dependencies in it. A shared
    /// requirement wins over one set under `[intune]` by an earlier adtwrap.
    pub fn intune_delivery(&self) -> IntuneDelivery {
        let mut d = self.intune.clone();
        let r = &self.requirements;
        d.min_free_disk_mb = r.min_free_disk_mb.or(d.min_free_disk_mb);
        d.min_memory_mb = r.min_memory_mb.or(d.min_memory_mb);
        d.min_processors = r.min_processors.or(d.min_processors);
        d.min_cpu_mhz = r.min_cpu_mhz.or(d.min_cpu_mhz);
        d.dependencies.extend(
            self.dependencies
                .iter()
                .filter(|x| x.intune_app_id().is_some() || x.package().is_some())
                .map(|x| IntuneDependency {
                    package: x.intune_app_id().is_none().then(|| x.package()).flatten(),
                    app_id: x.intune_app_id(),
                    auto_install: x.auto_install,
                }),
        );
        d
    }

    /// Configuration Manager's delivery with the shared requirements in it, and the shared
    /// dependencies that name an application there. `resolve` turns a package into its
    /// application name, when it can.
    pub fn configmgr_delivery(
        &self,
        resolve: &dyn Fn(&str) -> Option<String>,
    ) -> ConfigMgrDelivery {
        let mut d = self.configmgr.clone();
        let r = &self.requirements;
        d.min_free_disk_mb = r.min_free_disk_mb.or(d.min_free_disk_mb);
        d.min_memory_mb = r.min_memory_mb.or(d.min_memory_mb);
        d.min_processors = r.min_processors.or(d.min_processors);
        d.dependencies
            .extend(self.dependencies.iter().filter_map(|x| {
                let application = x
                    .configmgr_application()
                    .or_else(|| x.package().and_then(|p| resolve(&p)))?;
                Some(CmDependency {
                    application,
                    auto_install: x.auto_install,
                })
            }));
        d
    }

    /// Whether `[intune]` or `[configmgr]` still hold requirements or dependencies an
    /// earlier adtwrap kept there.
    pub fn has_tool_requirements(&self) -> bool {
        let i = &self.intune;
        let c = &self.configmgr;
        i.min_free_disk_mb.is_some()
            || i.min_memory_mb.is_some()
            || i.min_processors.is_some()
            || i.min_cpu_mhz.is_some()
            || !i.dependencies.is_empty()
            || c.min_free_disk_mb.is_some()
            || c.min_memory_mb.is_some()
            || c.min_processors.is_some()
            || !c.dependencies.is_empty()
    }

    /// Moves what `[intune]` and `[configmgr]` hold into the shared requirements and
    /// dependencies. Where the two differ, the stricter requirement is kept.
    pub fn move_tool_requirements(&mut self) {
        let max =
            |a: Option<u32>, b: Option<u32>, c: Option<u32>| [a, b, c].into_iter().flatten().max();
        let (i, c) = (&mut self.intune, &mut self.configmgr);
        let r = &mut self.requirements;
        r.min_free_disk_mb = max(
            r.min_free_disk_mb,
            i.min_free_disk_mb.take(),
            c.min_free_disk_mb.take(),
        );
        r.min_memory_mb = max(
            r.min_memory_mb,
            i.min_memory_mb.take(),
            c.min_memory_mb.take(),
        );
        r.min_processors = max(
            r.min_processors,
            i.min_processors.take(),
            c.min_processors.take(),
        );
        r.min_cpu_mhz = max(r.min_cpu_mhz, i.min_cpu_mhz.take(), None);
        for d in i.dependencies.drain(..) {
            self.dependencies.push(Dependency {
                package: given(&d.package),
                intune_app_id: given(&d.app_id),
                configmgr_application: None,
                auto_install: d.auto_install,
            });
        }
        for d in c.dependencies.drain(..) {
            self.dependencies.push(Dependency {
                package: None,
                intune_app_id: None,
                configmgr_application: Some(d.application),
                auto_install: d.auto_install,
            });
        }
    }
}

/// How Configuration Manager delivers the app: the script deployment type's run time, user
/// experience, restart, content, requirements, dependencies, the applications it supersedes
/// and the collections Publish-SCCM.ps1 deploys it to.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ConfigMgrDelivery {
    /// Maximum allowed run time in minutes; 60 when not set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_run_minutes: Option<u32>,
    /// Estimated installation time in minutes; 15 when not set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated_run_minutes: Option<u32>,
    /// Installation program visibility; hidden when not set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visibility: Option<CmVisibility>,
    /// "Allow users to view and interact with the program installation": needed for the
    /// toolkit's dialogs to reach the user when it runs as SYSTEM in Interactive mode.
    #[serde(skip_serializing_if = "is_false")]
    pub user_interaction: bool,
    /// What Configuration Manager does about a restart; by default the return code says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart: Option<CmRestart>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_free_disk_mb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_memory_mb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_processors: Option<u32>,
    /// Applications that must be on the device first, by their name in Configuration Manager.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<CmDependency>,
    /// Applications this one supersedes, by their name in Configuration Manager.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub supersedes: Vec<CmSupersedence>,
    /// What a client on a slow or unreliable network does; nothing when not set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slow_network: Option<CmSlowNetwork>,
    /// "Allow clients to use a fallback source location for content".
    #[serde(skip_serializing_if = "is_false")]
    pub content_fallback: bool,
    /// "Allow clients to share content with other clients on the same subnet" (BranchCache).
    #[serde(skip_serializing_if = "is_false")]
    pub branch_cache: bool,
    /// The collections the application is deployed to once it is made.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub deployments: Vec<CmDeployment>,
}

/// A deployment of the application to a collection. Its times count from the publish, as
/// the package is published more than once (another revision, another site).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CmDeployment {
    /// The collection's name in Configuration Manager, of devices or users.
    pub collection: String,
    #[serde(default)]
    pub purpose: CmPurpose,
    /// For a required deployment: the deadline, in days after the publish; 0 or none is
    /// as soon as possible.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_days: Option<u32>,
    #[serde(default)]
    pub notification: CmNotification,
    /// For a required deployment: install outside the maintenance windows.
    #[serde(default, skip_serializing_if = "is_false")]
    pub override_service_window: bool,
    /// For a required deployment: restart outside the maintenance windows.
    #[serde(default, skip_serializing_if = "is_false")]
    pub reboot_outside_service_window: bool,
    /// The collection to make when the site has none of that name; none: it must be there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create: Option<CmNewCollection>,
}

/// A collection Publish-SCCM.ps1 makes for a deployment when it is missing. One that is
/// there already is used as it is.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CmNewCollection {
    #[serde(default)]
    pub kind: CmCollectionKind,
    /// The console folder under Device Collections or User Collections, such as
    /// `Applications\{vendor}`; missing folders are made. None: the root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// The collection it is limited to; All Systems or All Users when not set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limiting: Option<String>,
    /// Active Directory groups, as `DOMAIN\Group`, whose members join it through a query
    /// rule each: users by `SecurityGroupName`, devices by `SystemGroupName`. Configuration
    /// Manager must have discovered the groups' members.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ad_groups: Vec<String>,
}

impl CmNewCollection {
    /// The collection it is limited to, or the kind's whole: All Systems, All Users.
    pub fn limiting(&self) -> &str {
        match self.limiting.as_deref().map(str::trim) {
            Some(l) if !l.is_empty() => l,
            _ => match self.kind {
                CmCollectionKind::Device => "All Systems",
                CmCollectionKind::User => "All Users",
            },
        }
    }
}

/// Devices or users.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CmCollectionKind {
    #[default]
    Device,
    User,
}

impl CmCollectionKind {
    /// As the cmdlets and the site drive name it: `Device`, `User`.
    pub fn cmdlet(self) -> &'static str {
        match self {
            Self::Device => "Device",
            Self::User => "User",
        }
    }
}

/// Whether the user installs it or it is installed (`-DeployPurpose`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CmPurpose {
    /// In Software Center for the user to install.
    #[default]
    Available,
    /// Installed by the deadline.
    Required,
}

impl CmPurpose {
    pub fn cmdlet(self) -> &'static str {
        match self {
            Self::Available => "Available",
            Self::Required => "Required",
        }
    }
}

/// What the user is shown (`-UserNotification`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CmNotification {
    /// "Display in Software Center and show all notifications".
    #[default]
    DisplayAll,
    /// "Display in Software Center, and only show notifications for computer restarts".
    DisplaySoftwareCenterOnly,
    /// "Hide in Software Center and all notifications".
    HideAll,
}

impl CmNotification {
    pub fn cmdlet(self) -> &'static str {
        match self {
            Self::DisplayAll => "DisplayAll",
            Self::DisplaySoftwareCenterOnly => "DisplaySoftwareCenterOnly",
            Self::HideAll => "HideAll",
        }
    }
}

impl ConfigMgrDelivery {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Installation program visibility (`-UserInteractionMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CmVisibility {
    #[default]
    Hidden,
    Normal,
    Minimized,
    Maximized,
}

impl CmVisibility {
    pub fn cmdlet(self) -> &'static str {
        match self {
            Self::Hidden => "Hidden",
            Self::Normal => "Normal",
            Self::Minimized => "Minimized",
            Self::Maximized => "Maximized",
        }
    }
}

/// What a client on a slow or unreliable network does with the content
/// (`-SlowNetworkDeploymentMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CmSlowNetwork {
    /// "Do not download content".
    #[default]
    DoNothing,
    /// "Download content from distribution point and run locally".
    Download,
}

impl CmSlowNetwork {
    pub fn cmdlet(self) -> &'static str {
        match self {
            Self::DoNothing => "DoNothing",
            Self::Download => "Download",
        }
    }
}

/// What Configuration Manager does after the install (`-RebootBehavior`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CmRestart {
    /// As the return code says.
    #[default]
    BasedOnExitCode,
    /// No specific action.
    NoAction,
    /// The program might force a restart.
    ProgramReboot,
    /// Configuration Manager forces a mandatory restart.
    ForceReboot,
}

impl CmRestart {
    pub fn cmdlet(self) -> &'static str {
        match self {
            Self::BasedOnExitCode => "BasedOnExitCode",
            Self::NoAction => "NoAction",
            Self::ProgramReboot => "ProgramReboot",
            Self::ForceReboot => "ForceReboot",
        }
    }
}

/// An application that must be on the device before this one.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CmDependency {
    /// The application's name in Configuration Manager.
    pub application: String,
    /// Install it automatically when it is missing.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub auto_install: bool,
}

/// An application this one supersedes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CmSupersedence {
    /// The application's name in Configuration Manager.
    pub application: String,
    /// Uninstall it before this one is installed; otherwise this one upgrades it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub uninstall: bool,
}

/// What Intune does about a restart after the install (`deviceRestartBehavior`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IntuneRestart {
    /// As the return code says (the return codes in Deployment).
    #[default]
    BasedOnReturnCode,
    /// Intune may restart the device without asking.
    Allow,
    /// Intune never restarts it.
    Suppress,
    /// Intune always restarts it.
    Force,
}

impl IntuneRestart {
    pub fn graph(self) -> &'static str {
        match self {
            Self::BasedOnReturnCode => "basedOnReturnCode",
            Self::Allow => "allow",
            Self::Suppress => "suppress",
            Self::Force => "force",
        }
    }
}

/// A requirement script: the device may have the app when it writes `True`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementScript {
    /// What it checks, as the admin center shows it.
    pub name: String,
    pub script: String,
    /// Run in 32-bit PowerShell on a 64-bit device.
    #[serde(default, skip_serializing_if = "is_false")]
    pub run_as_32bit: bool,
}

/// An app that must be on the device before this one: another package of the company, by
/// `Vendor\App` (the newest version published to Intune from adtwrap) or
/// `Vendor\App\Version`, or an Intune app by its id.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntuneDependency {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    /// Intune installs it first when it is missing; off, the app only waits until it is
    /// there.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub auto_install: bool,
}

fn yes() -> bool {
    true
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

/// What the welcome dialog's countdown does when it runs out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WelcomeCountdown {
    /// Close the apps once the user can no longer defer (`-CloseProcessesCountdown`).
    #[default]
    CloseApps,
    /// Close the apps even while the user can still defer (`-ForceCloseProcessesCountdown`).
    CloseAppsAlways,
    /// Go on with the install even while the user can still defer (`-ForceCountdown`).
    Continue,
}

impl WelcomeCountdown {
    pub fn parameter(self) -> &'static str {
        match self {
            Self::CloseApps => "-CloseProcessesCountdown",
            Self::CloseAppsAlways => "-ForceCloseProcessesCountdown",
            Self::Continue => "-ForceCountdown",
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
    /// The last day the user may defer, as `yyyy-MM-dd` or `yyyy-MM-ddTHH:mm` (`-DeferDeadline`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defer_deadline: Option<String>,
    /// Offer deferral only while one of the apps to close is running (`-AllowDeferCloseProcesses`).
    #[serde(skip_serializing_if = "is_false")]
    pub defer_only_when_running: bool,
    /// Minutes before the user is asked again after deferring (`-DeferRunInterval`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defer_run_interval_minutes: Option<u32>,
    pub close_countdown: u32,
    /// What happens when the countdown runs out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub countdown: Option<WelcomeCountdown>,
    /// Ask the user to save open documents before the apps close (`-PromptToSave`).
    #[serde(skip_serializing_if = "is_false")]
    pub prompt_to_save: bool,
    /// Free disk space the install needs, in MB, for the disk space check (`-RequiredDiskSpace`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required_disk_mb: Option<u32>,
    pub persist_prompt: bool,
    pub check_disk_space: bool,
    /// Stop an install with exit code 1618 (try again later) while Windows waits for a
    /// restart from servicing, Windows Update or Configuration Manager.
    #[serde(skip_serializing_if = "is_false")]
    pub block_on_pending_reboot: bool,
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
            defer_deadline: None,
            defer_only_when_running: false,
            defer_run_interval_minutes: None,
            close_countdown: 60,
            countdown: None,
            prompt_to_save: false,
            required_disk_mb: None,
            persist_prompt: true,
            check_disk_space: true,
            block_on_pending_reboot: false,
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
    /// MSI only: the shortcuts the Shortcut table creates.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shortcuts: Vec<SourceShortcut>,
    /// MSI only: the file types it registers, from its Extension and Registry tables.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub file_types: Vec<SourceFileType>,
    /// MSI only: the public properties (upper-case names) in its Property table, with the
    /// values the MSI sets them to. What can be set on the command line.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub properties: std::collections::BTreeMap<String, String>,
}

/// A shortcut an MSI creates, read from its Shortcut table.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SourceShortcut {
    /// The shortcut's name, without `.lnk`.
    pub name: String,
    /// Where it is created, e.g. `Desktop` or `Start menu\7-Zip`.
    pub location: String,
    /// What it starts: a file name, or the formatted target as the MSI writes it.
    pub target: String,
    /// An advertised shortcut points at a feature: starting it checks the feature's
    /// components and can start a Windows Installer repair.
    #[serde(skip_serializing_if = "is_false")]
    pub advertised: bool,
}

/// A file type an MSI registers.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SourceFileType {
    /// The extension with its dot, e.g. `.7z`.
    pub extension: String,
    /// The ProgID it points at, when there is one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prog_id: String,
    /// The program that opens it, as far as the MSI says.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub opens_with: String,
    /// Registered through the Extension table: opening such a file checks the feature and
    /// can start a Windows Installer repair, like an advertised shortcut.
    #[serde(skip_serializing_if = "is_false")]
    pub advertised: bool,
}

impl SourceInfo {
    /// The advertised shortcuts among the ones the MSI creates.
    pub fn advertised_shortcuts(&self) -> impl Iterator<Item = &SourceShortcut> {
        self.shortcuts.iter().filter(|s| s.advertised)
    }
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
    /// The variant the step belongs to: it runs only where that variant applies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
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
            variant: None,
        }
    }
}

/// The commands whose arguments `-SecureArgumentList` keeps out of the toolkit log.
pub const HIDES_ARGUMENTS: &[&str] = &[
    "Start-ADTProcess",
    "Start-ADTProcessAsUser",
    "Start-ADTMsiProcess",
    "Start-ADTMsiProcessAsUser",
    "Start-ADTMspProcess",
    "Uninstall-ADTApplication",
];

/// The parameters `-SecureArgumentList` hides.
pub const SECRET_PARAMS: &[&str] = &["ArgumentList", "AdditionalArgumentList"];

/// Words in an argument that suggest a licence key, password or token.
const SECRET_WORDS: &[&str] = &[
    "PIDKEY",
    "SERIALNUMBER",
    "SERIAL_NUMBER",
    "LICENSEKEY",
    "LICENCEKEY",
    "LICENSE_KEY",
    "LICENCE_KEY",
    "PRODUCTKEY",
    "PRODUCT_KEY",
    "PASSWORD",
    "PASSWD",
    "APIKEY",
    "API_KEY",
    "TOKEN=",
    "SECRET",
];

impl Action {
    /// Whether the command can keep its arguments out of the log.
    pub fn can_hide_arguments(&self) -> bool {
        self.command
            .as_deref()
            .is_some_and(|c| HIDES_ARGUMENTS.iter().any(|h| h.eq_ignore_ascii_case(c)))
    }

    /// Whether `-SecureArgumentList` is on.
    pub fn hides_arguments(&self) -> bool {
        self.can_hide_arguments()
            && self.params.iter().any(|(k, v)| {
                k.eq_ignore_ascii_case("SecureArgumentList") && *v == ParamValue::Bool(true)
            })
    }

    /// The argument parameter whose value looks like a licence key, password or token.
    pub fn secret_looking_param(&self) -> Option<&str> {
        fn texts(v: &ParamValue, out: &mut Vec<String>) {
            match v {
                ParamValue::String(s) => out.push(s.to_ascii_uppercase()),
                ParamValue::Array(a) => a.iter().for_each(|x| texts(x, out)),
                _ => {}
            }
        }
        self.params.iter().find_map(|(k, v)| {
            let mut t = Vec::new();
            if SECRET_PARAMS.iter().any(|p| p.eq_ignore_ascii_case(k)) {
                texts(v, &mut t);
            }
            t.iter()
                .any(|s| SECRET_WORDS.iter().any(|w| s.contains(w)))
                .then_some(k.as_str())
        })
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

/// The Windows architecture a variant is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VariantArch {
    X64,
    X86,
    Arm64,
}

impl VariantArch {
    /// The name `RuntimeInformation.OSArchitecture` gives it.
    pub fn os_architecture(self) -> &'static str {
        match self {
            Self::X64 => "X64",
            Self::X86 => "X86",
            Self::Arm64 => "Arm64",
        }
    }
}

/// One installer of several in a package, for one architecture or Windows display language.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Variant {
    /// How steps refer to it, e.g. `x64` or `Swedish`.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arch: Option<VariantArch>,
    /// Two-letter language of Windows's display language, e.g. `SV`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Rules that must also match where this variant applies, and are not looked at
    /// elsewhere.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub detection: Vec<DetectionRule>,
}

impl Variant {
    fn language_code(&self) -> Option<String> {
        self.language
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_ascii_uppercase)
    }

    /// Whether it says where it applies.
    pub fn is_limited(&self) -> bool {
        self.arch.is_some() || self.language_code().is_some()
    }

    /// Where it applies, in the deployment script (PSADT's own variables). `None` when
    /// it applies everywhere.
    pub fn deploy_condition(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(a) = self.arch {
            parts.push(format!("$envOSArchitecture -eq '{}'", a.os_architecture()));
        }
        if let Some(l) = self.language_code() {
            parts.push(format!("$currentUILanguage -eq '{}'", quoted(&l)));
        }
        (!parts.is_empty()).then(|| parts.join(" -and "))
    }

    /// Where it applies, in a detection script, which runs without the toolkit.
    pub fn detect_condition(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(a) = self.arch {
            parts.push(format!(
                "[System.Runtime.InteropServices.RuntimeInformation, mscorlib, Version = 4.0.0.0, Culture = neutral, PublicKeyToken = b77a5c561934e089]::OSArchitecture -eq '{}'",
                a.os_architecture()
            ));
        }
        if let Some(l) = self.language_code() {
            parts.push(format!(
                "[System.Globalization.CultureInfo]::CurrentUICulture.TwoLetterISOLanguageName -eq '{}'",
                quoted(&l)
            ));
        }
        (!parts.is_empty()).then(|| parts.join(" -and "))
    }

    /// For people: `x64 Windows`, `Windows in SV`, or both.
    pub fn describe(&self) -> String {
        let arch = self.arch.map(|a| match a {
            VariantArch::X64 => "x64",
            VariantArch::X86 => "32-bit",
            VariantArch::Arm64 => "Arm64",
        });
        match (arch, self.language_code()) {
            (Some(a), Some(l)) => format!("{a} Windows in {l}"),
            (Some(a), None) => format!("{a} Windows"),
            (None, Some(l)) => format!("Windows in {l}"),
            (None, None) => "every computer".into(),
        }
    }
}

impl Project {
    /// The Windows architectures the package can be offered on, as `x86`, `x64`, `arm64`:
    /// what its variants are for, else what the app's own architecture runs on (a 32-bit
    /// app runs on 64-bit Windows too).
    pub fn os_architectures(&self) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = self
            .variants
            .iter()
            .filter_map(|v| v.arch)
            .map(|a| match a {
                VariantArch::X86 => "x86",
                VariantArch::X64 => "x64",
                VariantArch::Arm64 => "arm64",
            })
            .collect();
        if out.is_empty() || self.variants.iter().any(|v| v.arch.is_none()) {
            out.extend(match self.app.arch {
                Arch::X86 => &["x86", "x64"][..],
                Arch::X64 => &["x64"][..],
                Arch::Arm64 => &["arm64"][..],
            });
        }
        let order = |a: &&str| ["x86", "x64", "arm64"].iter().position(|x| x == a);
        out.sort_by_key(order);
        out.dedup();
        out
    }

    /// Whether a variant has detection rules of its own, which only a script can apply.
    pub fn has_variant_detection(&self) -> bool {
        self.variants
            .iter()
            .any(|v| v.is_limited() && !v.detection.is_empty())
    }

    /// The variant a step names, when there is one by that name.
    pub fn variant(&self, name: &str) -> Option<&Variant> {
        self.variants
            .iter()
            .find(|v| v.name.trim().eq_ignore_ascii_case(name.trim()))
    }
}

/// `s` for between single quotes in PowerShell, which ends such a string at a typographic
/// quote as well.
fn quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        out.push(c);
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(c);
        }
    }
    out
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
mod requirement_tests {
    use super::*;

    #[test]
    fn a_package_is_offered_where_its_variants_run() {
        let mut p = Project::new(App::new("V", "A", "1.0"));
        assert_eq!(p.os_architectures(), ["x64"]);
        p.app.arch = Arch::X86;
        assert_eq!(p.os_architectures(), ["x86", "x64"]);
        p.app.arch = Arch::X64;
        p.variants = vec![
            Variant {
                name: "x64".into(),
                arch: Some(VariantArch::X64),
                ..Default::default()
            },
            Variant {
                name: "x86".into(),
                arch: Some(VariantArch::X86),
                ..Default::default()
            },
        ];
        assert_eq!(p.os_architectures(), ["x86", "x64"]);
        // A variant for a language only runs on the app's own architecture.
        p.variants = vec![Variant {
            name: "sv".into(),
            language: Some("SV".into()),
            ..Default::default()
        }];
        assert_eq!(p.os_architectures(), ["x64"]);
    }

    #[test]
    fn shared_requirements_win_and_older_ones_still_count() {
        let mut p = Project::new(App::new("V", "A", "1.0"));
        p.intune.min_memory_mb = Some(2048);
        p.configmgr.min_free_disk_mb = Some(500);
        p.intune.dependencies.push(IntuneDependency {
            package: Some("V\\Old".into()),
            app_id: None,
            auto_install: true,
        });
        p.requirements.min_memory_mb = Some(4096);
        p.dependencies.push(Dependency {
            package: Some("V\\Runtime".into()),
            configmgr_application: Some("Runtime 2".into()),
            ..Default::default()
        });
        p.dependencies.push(Dependency {
            intune_app_id: Some("00000000-0000-0000-0000-000000000001".into()),
            package: Some("V\\Tool".into()),
            auto_install: false,
            ..Default::default()
        });
        let i = p.intune_delivery();
        assert_eq!(i.min_memory_mb, Some(4096));
        assert_eq!(i.dependencies.len(), 3);
        assert_eq!(i.dependencies[1].package.as_deref(), Some("V\\Runtime"));
        // An Intune app id wins over the package there.
        assert!(i.dependencies[2].package.is_none() && !i.dependencies[2].auto_install);
        let c = p.configmgr_delivery(&|pkg| (pkg == "V\\Tool").then(|| "V Tool 3".to_string()));
        assert_eq!(c.min_free_disk_mb, Some(500));
        assert_eq!(c.min_memory_mb, Some(4096));
        let names: Vec<&str> = c
            .dependencies
            .iter()
            .map(|d| d.application.as_str())
            .collect();
        assert_eq!(names, ["Runtime 2", "V Tool 3"]);

        // Moving keeps the stricter value and every dependency.
        p.move_tool_requirements();
        assert!(!p.has_tool_requirements());
        assert_eq!(p.requirements.min_memory_mb, Some(4096));
        assert_eq!(p.requirements.min_free_disk_mb, Some(500));
        assert_eq!(p.dependencies.len(), 3);
        assert_eq!(p.dependencies[2].package.as_deref(), Some("V\\Old"));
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
    fn per_user_round_trips_and_is_left_out_when_unused() {
        let src = r#"
            [app]
            vendor = "Contoso"
            name = "App"
            version = "1.0"

            [per_user]
            cleanup_on_uninstall = false

            [[per_user.registry]]
            key = 'Software\Contoso\App'
            name = "Theme"
            type = "DWord"
            value = 1

            [[per_user.files]]
            source = "settings.json"
            base = "LocalAppData"
            destination = 'Contoso\App'

            [per_user.installer]
            file = "AppUserSetup.exe"
            arguments = "/VERYSILENT"
        "#;
        let p: Project = toml::from_str(src).unwrap();
        assert!(p.per_user.is_active() && !p.per_user.cleanup_on_uninstall);
        assert_eq!(p.per_user.registry[0].kind, RegistryType::DWord);
        assert_eq!(p.per_user.files[0].base, ProfileFolder::LocalAppData);
        assert!(p.per_user.files[0].overwrite);
        let inst = p.per_user.installer.as_ref().unwrap();
        assert_eq!(inst.success_exit_codes, vec![0]);
        let again: Project = toml::from_str(&toml::to_string(&p).unwrap()).unwrap();
        assert_eq!(p, again);

        let plain = Project::new(App::new("V", "N", "1"));
        assert!(!toml::to_string(&plain).unwrap().contains("per_user"));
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
