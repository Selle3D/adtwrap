//! A company: its root folder and `<root>\.adtwrap\company.toml`.
//!
//! The settings live inside the company folder so they travel with it, also on a shared
//! drive. Secrets never do: passwords and tokens belong in Windows Credential Manager.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use adtwrap_types::ParamValue;
use serde::{Deserialize, Serialize};

use crate::{Error, PackageDefaults, Result, io, read_toml, write_toml};

pub const DIR: &str = ".adtwrap";
pub const FILE: &str = "company.toml";

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CompanyConfig {
    /// Shown in PSADT dialogs (`Toolkit.CompanyName`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub company_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_template: Option<String>,
    pub branding: Branding,
    /// Put before `Vendor_Name` in the Active Setup key of a new package, so the company's
    /// entries sort together (`Contoso_Igor_Pavlov_7-Zip`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_setup_prefix: Option<String>,
    /// What a new package starts with; wins over the packager's own defaults.
    #[serde(skip_serializing_if = "PackageDefaults::is_empty")]
    pub package_defaults: PackageDefaults,
    /// Defaults for `config.psd1`, overridden per project by `[config]`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub config: BTreeMap<String, BTreeMap<String, ParamValue>>,
    pub intune: Intune,
    pub sccm: Sccm,
    pub signing: Signing,
}

/// Paths are relative to `<root>\.adtwrap`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Branding {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_dark: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub banner: Option<String>,
    /// `#0B5CAD`; written to `UI.FluentAccentColor`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Intune {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Whether the Intune sign-in is kept in Credential Manager between runs (the default).
    /// `false` keeps it in memory only, so each start of adtwrap signs in again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remember_sign_in: Option<bool>,
}

impl Intune {
    pub fn remembers_sign_in(&self) -> bool {
        self.remember_sign_in.unwrap_or(true)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Sccm {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site_server: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_share: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dp_groups: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SigningMethod {
    #[default]
    None,
    Thumbprint,
    Pfx,
    TrustedSigning,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Signing {
    pub method: SigningMethod,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pfx_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp_server: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trusted_signing_account: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Company {
    pub name: String,
    pub root: PathBuf,
    pub config: CompanyConfig,
}

impl Company {
    /// Opens a company folder. A folder without `.adtwrap\company.toml` is a company with
    /// default settings; the file is written the first time something is saved.
    pub fn open(name: &str, root: &Path) -> Result<Self> {
        if !root.is_dir() {
            return Err(Error::Invalid(format!(
                "the company folder {} does not exist",
                root.display()
            )));
        }
        let file = root.join(DIR).join(FILE);
        let config = if file.is_file() {
            read_toml(&file)?
        } else {
            CompanyConfig::default()
        };
        Ok(Self {
            name: name.into(),
            root: root.into(),
            config,
        })
    }

    pub fn save(&self) -> Result<()> {
        write_toml(
            &self.root.join(DIR).join(FILE),
            &self.config,
            "# adtwrap company settings. Secrets are kept in Windows Credential Manager, never here.",
        )
    }

    pub fn meta_dir(&self) -> PathBuf {
        self.root.join(DIR)
    }

    pub fn templates_dir(&self) -> PathBuf {
        self.meta_dir().join("templates")
    }

    /// A branding file, resolved against `.adtwrap`; `None` when `rel` is not a relative
    /// path inside it.
    pub fn asset(&self, rel: &str) -> Option<PathBuf> {
        adtwrap_core::join_inside(&self.meta_dir(), rel)
    }

    /// Template names in `.adtwrap\templates`.
    pub fn templates(&self) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(self.templates_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .collect();
        out.sort_by_key(|n| n.to_ascii_lowercase());
        out
    }

    pub fn template_dir(&self, name: &str) -> Option<PathBuf> {
        if adtwrap_types::relpath::plain_name_problem(name).is_some() {
            return None;
        }
        let dir = self.templates_dir().join(name);
        dir.is_dir().then_some(dir)
    }

    /// Creates the company folder layout when it is missing.
    pub fn init(name: &str, root: &Path) -> Result<Self> {
        std::fs::create_dir_all(root.join(DIR).join("templates")).map_err(io(root))?;
        std::fs::create_dir_all(root.join(DIR).join("assets")).map_err(io(root))?;
        let c = Self::open(name, root)?;
        if !root.join(DIR).join(FILE).is_file() {
            c.save()?;
        }
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_save_open() {
        let dir = tempfile::tempdir().unwrap();
        let mut c = Company::init("Contoso", dir.path()).unwrap();
        c.config.company_name = Some("Contoso Ltd IT".into());
        c.config
            .config
            .entry("Toolkit".into())
            .or_default()
            .insert("LogPath".into(), "$envWinDir\\Logs\\Contoso".into());
        c.config.sccm.dp_groups = vec!["All DPs".into()];
        c.save().unwrap();
        std::fs::create_dir_all(c.templates_dir().join("contoso-standard")).unwrap();
        let back = Company::open("Contoso", dir.path()).unwrap();
        assert_eq!(back.config, c.config);
        assert_eq!(back.templates(), ["contoso-standard"]);
    }

    #[test]
    fn templates_and_assets_stay_inside_adtwrap() {
        let dir = tempfile::tempdir().unwrap();
        let c = Company::init("Contoso", dir.path()).unwrap();
        // A folder beside `templates` that `..` would otherwise reach.
        std::fs::create_dir_all(c.meta_dir().join("assets")).unwrap();
        assert_eq!(c.template_dir(r"..\assets"), None);
        assert_eq!(c.template_dir(r"\\attacker\share"), None);
        assert_eq!(c.asset(r"\\attacker\share\logo.png"), None);
        assert_eq!(c.asset(r"..\..\logo.png"), None);
        assert_eq!(
            c.asset(r"assets\logo.png"),
            Some(c.meta_dir().join(r"assets\logo.png"))
        );
    }

    #[test]
    fn a_company_toml_from_before_the_defaults_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(DIR)).unwrap();
        std::fs::write(
            dir.path().join(DIR).join(FILE),
            r##"# adtwrap company settings.

company_name = "Contoso IT"
default_template = "contoso"

[branding]
accent_color = "#0B5CAD"

[config.Toolkit]
LogPath = 'C:\Logs'

[intune]

[sccm]
site_code = "P01"
dp_groups = ["All DPs"]

[signing]
method = "none"
"##,
        )
        .unwrap();
        let c = Company::open("Contoso", dir.path()).unwrap();
        assert_eq!(c.config.company_name.as_deref(), Some("Contoso IT"));
        assert!(c.config.package_defaults.is_empty());
        assert_eq!(c.config.active_setup_prefix, None);

        // And the new parts round-trip.
        let mut c = c;
        c.config.active_setup_prefix = Some("Contoso".into());
        c.config.package_defaults.deploy_mode = Some(adtwrap_types::DeployMode::Silent);
        c.config.package_defaults.categories = Some(vec!["Utilities".into()]);
        c.save().unwrap();
        let back = Company::open("Contoso", dir.path()).unwrap();
        assert_eq!(back.config, c.config);
    }

    #[test]
    fn missing_folder_is_an_error() {
        assert!(Company::open("X", Path::new(r"Z:\does\not\exist")).is_err());
    }
}
