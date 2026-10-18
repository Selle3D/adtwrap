//! Global settings in `%APPDATA%\adtwrap\settings.toml`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Result, read_toml, write_toml};

pub const FILE: &str = "settings.toml";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub companies: Vec<CompanyRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_company: Option<String>,
    pub features: Features,
    pub paths: Paths,
    pub psadt: PsadtSettings,
    pub appearance: Appearance,
    pub sandbox: SandboxSettings,
    pub package_pattern: String,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intune_win_app_util: Option<PathBuf>,
    /// Where Windows Sandbox runs are prepared; defaults to `%USERPROFILE%.adtwrapsandbox`.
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
            active_company: None,
            features: Features::default(),
            paths: Paths::default(),
            psadt: PsadtSettings::default(),
            appearance: Appearance::default(),
            sandbox: SandboxSettings::default(),
            package_pattern: "{vendor}_{name}_{version}_{arch}_{lang}_{rev}".into(),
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

    pub fn add_company(&mut self, name: &str, root: &Path) -> Result<()> {
        if self.company(name).is_some() {
            return Err(crate::Error::Exists(format!("company `{name}`")));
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
    fn removing_the_active_company_moves_on() {
        let mut s = Settings::default();
        s.add_company("A", Path::new("a")).unwrap();
        s.add_company("B", Path::new("b")).unwrap();
        assert!(s.remove_company("a"));
        assert_eq!(s.active_company.as_deref(), Some("B"));
    }
}
