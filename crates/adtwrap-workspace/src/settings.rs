//! Global settings in `%APPDATA%\adtwrap\settings.toml`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{PackageDefaults, Result, read_toml, write_toml};

pub const FILE: &str = "settings.toml";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub companies: Vec<CompanyRef>,
    /// The folders the team's companies live in, where new ones are looked for.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub company_roots: Vec<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_company: Option<String>,
    pub features: Features,
    pub paths: Paths,
    pub psadt: PsadtSettings,
    pub appearance: Appearance,
    pub sandbox: SandboxSettings,
    pub package_pattern: String,
    pub startup: Startup,
    /// What a test run starts with in the Test step.
    pub test: TestDefaults,
    /// The packager's own defaults for new packages; the company's win over them.
    #[serde(skip_serializing_if = "PackageDefaults::is_empty")]
    pub package_defaults: PackageDefaults,
}

/// What the window does when it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Startup {
    /// Open the package that was open when the window closed, on the step it was on.
    pub reopen_last: bool,
}

impl Default for Startup {
    fn default() -> Self {
        Self { reopen_last: true }
    }
}

/// The choices a test run starts with in the Test step; each can be changed there for the
/// package open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TestDefaults {
    /// `sandbox` or `local`.
    pub place: String,
    /// The steps, comma separated: `Install,Uninstall`, `Install`, `Uninstall`, `Repair`.
    pub sequence: String,
    /// `Silent`, `Interactive` or `NonInteractive`.
    pub mode: String,
    pub network: bool,
    /// Record what each step changes and fail an uninstall that leaves something behind.
    pub footprint: bool,
    /// The extra scenarios: `uninstall_missing`, `reinstall`, `repair`, `launch`, ...
    pub checks: Vec<String>,
    pub keep_open: bool,
}

impl Default for TestDefaults {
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompanyRef {
    pub name: String,
    pub root: PathBuf,
}

/// Deployment tools. A tool that is off is hidden in the window and skipped at build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Features {
    pub intune: bool,
    pub sccm: bool,
    /// Omnissa Workspace ONE UEM: a zip and a detection script to upload by hand.
    pub workspaceone: bool,
}

impl Default for Features {
    fn default() -> Self {
        Self {
            intune: true,
            sccm: true,
            workspaceone: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Paths {
    /// Defaults to `%LOCALAPPDATA%\adtwrap-cache`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub psadt_cache: Option<PathBuf>,
    /// No longer used, since adtwrap packs the `.intunewin` file itself. Still read, so that
    /// settings written by an earlier version load, and dropped the next time they are saved.
    #[serde(skip_serializing)]
    pub intune_win_app_util: Option<PathBuf>,
    /// Where Windows Sandbox runs are prepared; defaults to `%USERPROFILE%\.adtwrap\sandbox`.
    /// Must be a local folder outside AppData.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PsadtSource {
    #[default]
    Auto,
    LocalModule,
    Download,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PsadtSettings {
    pub source: PsadtSource,
    pub default_version: String,
    pub check_for_updates: bool,
}

impl Default for PsadtSettings {
    fn default() -> Self {
        Self {
            source: PsadtSource::Auto,
            default_version: "4.1.8".into(),
            check_for_updates: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    pub theme: Theme,
    pub editor_font: String,
    pub editor_font_size: u32,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            editor_font: "Cascadia Mono".into(),
            editor_font_size: 13,
        }
    }
}

/// The Windows Sandbox machine that test runs use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SandboxSettings {
    /// Memory in MB; Windows Sandbox gives 4096 unless told otherwise.
    pub memory_mb: u32,
    /// Turn Smart App Control off inside the sandbox, as on most managed computers. With it
    /// on, every unsigned MSI waits about two minutes for a cloud answer.
    pub smart_app_control_off: bool,
}

impl Default for SandboxSettings {
    fn default() -> Self {
        Self {
            memory_mb: 8192,
            smart_app_control_off: false,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            companies: Vec::new(),
            company_roots: Vec::new(),
            active_company: None,
            features: Features::default(),
            paths: Paths::default(),
            psadt: PsadtSettings::default(),
            appearance: Appearance::default(),
            sandbox: SandboxSettings::default(),
            package_pattern: "{vendor}_{name}_{version}_{arch}_{lang}_{rev}".into(),
            startup: Startup::default(),
            test: TestDefaults::default(),
            package_defaults: PackageDefaults::default(),
        }
    }
}

impl Settings {
    /// Loads settings from `dir`, or defaults when there are none yet.
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join(FILE);
        if path.is_file() {
            read_toml(&path)
        } else {
            Ok(Self::default())
        }
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        write_toml(
            &dir.join(FILE),
            self,
            "# adtwrap settings. Edited from Settings in the window.",
        )
    }

    pub fn company(&self, name: &str) -> Option<&CompanyRef> {
        self.companies
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }

    pub fn active(&self) -> Option<&CompanyRef> {
        self.active_company
            .as_deref()
            .and_then(|n| self.company(n))
            .or_else(|| self.companies.first())
    }

    /// The company registered for the folder `root`, however the path is spelled.
    pub fn company_at(&self, root: &Path) -> Option<&CompanyRef> {
        let key = |p: &Path| {
            let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            p.display()
                .to_string()
                .trim_end_matches(['\\', '/'])
                .to_lowercase()
        };
        let wanted = key(root);
        self.companies.iter().find(|c| key(&c.root) == wanted)
    }

    pub fn add_company(&mut self, name: &str, root: &Path) -> Result<()> {
        if self.company(name).is_some() {
            return Err(crate::Error::Exists(format!("company `{name}`")));
        }
        if !root.is_absolute() {
            return Err(crate::Error::Invalid(format!(
                "the company folder {} is not a full path",
                root.display()
            )));
        }
        if let Some(c) = self.company_at(root) {
            return Err(crate::Error::Invalid(format!(
                "{} is added already, as the company {}",
                root.display(),
                c.name
            )));
        }
        self.companies.push(CompanyRef {
            name: name.into(),
            root: root.into(),
        });
        if self.active_company.is_none() {
            self.active_company = Some(name.into());
        }
        Ok(())
    }

    pub fn remove_company(&mut self, name: &str) -> bool {
        let before = self.companies.len();
        self.companies
            .retain(|c| !c.name.eq_ignore_ascii_case(name));
        if self
            .active_company
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case(name))
        {
            self.active_company = self.companies.first().map(|c| c.name.clone());
        }
        before != self.companies.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_load_and_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Settings::load(dir.path()).unwrap();
        assert_eq!(s, Settings::default());
        s.add_company("Contoso", Path::new(r"\\fs01\Packaging\Contoso"))
            .unwrap();
        s.add_company("Fabrikam", Path::new(r"D:\Packaging\Fabrikam"))
            .unwrap();
        assert!(s.add_company("contoso", Path::new("x")).is_err());
        s.features.intune = false;
        s.features.workspaceone = true;
        s.save(dir.path()).unwrap();
        let back = Settings::load(dir.path()).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.active().unwrap().name, "Contoso");
    }

    #[test]
    fn settings_without_workspaceone_load_with_it_off() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(FILE),
            "[features]\nintune = true\nsccm = false\n",
        )
        .unwrap();
        let s = Settings::load(dir.path()).unwrap();
        assert!(s.features.intune && !s.features.sccm && !s.features.workspaceone);
    }

    #[test]
    fn settings_naming_the_intune_packer_load_and_drop_it_when_saved() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(FILE);
        std::fs::write(
            &file,
            "[paths]\nintune_win_app_util = 'C:\\Tools\\IntuneWinAppUtil.exe'\n",
        )
        .unwrap();
        let s = Settings::load(dir.path()).unwrap();
        s.save(dir.path()).unwrap();
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(!saved.contains("intune_win_app_util"), "{saved}");
        Settings::load(dir.path()).unwrap();
    }

    #[test]
    fn settings_from_before_the_defaults_load_with_the_built_in_ones() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(FILE),
            r#"# adtwrap settings. Edited from Settings in the window.

active_company = "Contoso"
package_pattern = "{vendor}_{name}_{version}"

[[companies]]
name = "Contoso"
root = 'D:\Packaging\Contoso'

[features]
intune = true
sccm = false
workspaceone = false

[paths]

[psadt]
source = "auto"
default_version = "4.1.8"
check_for_updates = true

[appearance]
theme = "dark"
editor_font = "Cascadia Mono"
editor_font_size = 13

[sandbox]
memory_mb = 8192
smart_app_control_off = true
"#,
        )
        .unwrap();
        let s = Settings::load(dir.path()).unwrap();
        assert_eq!(s.active().unwrap().name, "Contoso");
        assert!(s.startup.reopen_last);
        assert_eq!(s.test, TestDefaults::default());
        assert!(s.package_defaults.is_empty());

        // The new sections round-trip.
        let mut s = s;
        s.startup.reopen_last = false;
        s.test.checks = vec!["reinstall".into()];
        s.package_defaults.lang = Some("SV".into());
        s.package_defaults.reboot_exit_codes = Some(vec![3010]);
        s.save(dir.path()).unwrap();
        assert_eq!(Settings::load(dir.path()).unwrap(), s);
    }

    #[test]
    fn removing_the_active_company_moves_on() {
        let mut s = Settings::default();
        s.add_company("A", Path::new(r"D:\a")).unwrap();
        s.add_company("B", Path::new(r"D:\b")).unwrap();
        // Not a full path, and a folder that is added already under another name.
        assert!(s.add_company("C", Path::new("c")).is_err());
        assert!(s.add_company("C", Path::new(r"d:\A\")).is_err());
        assert_eq!(s.companies.len(), 2);
        assert!(s.remove_company("a"));
        assert_eq!(s.active_company.as_deref(), Some("B"));
    }
}
