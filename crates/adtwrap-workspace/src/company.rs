//! A company: its root folder and `<root>\.adtwrap\company.toml`.
//!
//! The settings live inside the company folder so they travel with it, also on a shared
//! drive. Secrets never do: passwords and tokens belong in Windows Credential Manager.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use adtwrap_core::Inside;
use adtwrap_types::ParamValue;
use serde::{Deserialize, Serialize};

use crate::{Error, PackageDefaults, Result, io, read_toml};

pub const DIR: &str = ".adtwrap";
pub const FILE: &str = "company.toml";

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CompanyConfig {
    /// What the company is called in adtwrap: the name every packager who joins the folder
    /// gets for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The deployment tools the company uses; what is not said here is each packager's
    /// own choice.
    #[serde(skip_serializing_if = "CompanyFeatures::is_empty")]
    pub features: CompanyFeatures,
    /// The PSAppDeployToolkit version the company's packages are built with; without it,
    /// each packager's own setting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub psadt_version: Option<String>,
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
    /// Publishing needs an approval of the build by someone other than the packager who
    /// built it (four eyes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub require_approval: Option<bool>,
    /// A random id, made with the first reviewer. Approvals are signed for it, so one given
    /// in another company does not count here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub company_id: Option<String>,
    /// Whose approvals count where the company requires one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reviewers: Vec<Reviewer>,
}

/// Someone who may approve builds, and the certificate they sign approvals with. A reviewer
/// with a new certificate is listed once more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reviewer {
    pub name: String,
    /// The Windows account, `DOMAIN\user`: a build it made is approved by someone else.
    pub account: String,
    /// The SHA-256 of the certificate, in hexadecimal.
    pub certificate_sha256: String,
}

/// The deployment tools a company has decided on, for everyone: on, off, or not said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CompanyFeatures {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intune: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sccm: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspaceone: Option<bool>,
}

impl CompanyFeatures {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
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
    /// The console folder under Software Library › Applications that a new application is
    /// moved to, such as `Vendors\{vendor}`; `{vendor}` and `{name}` are the package's.
    /// Empty leaves it in the Applications root.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_folder: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SigningMethod {
    #[default]
    None,
    Thumbprint,
    Pfx,
    TrustedSigning,
    /// Keyfactor SignServer: each file is sent to the company's server, which signs it.
    SignServer,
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
    /// The SignServer address files are posted to, such as
    /// `https://signserver.example.com/signserver/process`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signserver_url: Option<String>,
    /// The SignServer worker that signs PowerShell files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signserver_worker: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Company {
    pub name: String,
    pub root: PathBuf,
    pub config: CompanyConfig,
}

impl Company {
    /// Opens a company folder. A folder without `.adtwrap\company.toml` is a company with
    /// default settings; the file is written the first time something is saved. One whose
    /// file cannot be reached or read is an error: it may require an approval, say, and its
    /// defaults do not.
    pub fn open(name: &str, root: &Path) -> Result<Self> {
        if !root.is_dir() {
            return Err(Error::Invalid(format!(
                "the company folder {} does not exist",
                root.display()
            )));
        }
        let file = root.join(DIR).join(FILE);
        let config = match std::fs::symlink_metadata(&file) {
            Ok(_) => read_toml(&file)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Windows says the same of a file that is not there and of a share that is
                // away, so the folders are asked too.
                let meta = root.join(DIR);
                let listed = |dir: &Path, name: &str| -> Result<bool> {
                    for e in std::fs::read_dir(dir).map_err(io(dir))? {
                        let e = e.map_err(io(dir))?;
                        if e.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
                            return Ok(true);
                        }
                    }
                    Ok(false)
                };
                if listed(root, DIR)? && listed(&meta, FILE)? {
                    return Err(io(&file)(e));
                }
                CompanyConfig::default()
            }
            Err(e) => return Err(io(&file)(e)),
        };
        Ok(Self {
            name: name.into(),
            root: root.into(),
            config,
        })
    }

    pub fn save(&self) -> Result<()> {
        let text = crate::toml_text(
            &self.config,
            "# adtwrap company settings. Secrets are kept in Windows Credential Manager, never here.",
        );
        self.write_file(&self.root.join(DIR).join(FILE), text.as_bytes())
    }

    /// The company folder for writing without being led out of it: every packager can write
    /// there, and could put a link in the way.
    pub fn inside(&self) -> Inside {
        Inside::new(&self.root)
    }

    /// Writes a file of the company's, and the folders on the way to it, whole or not at all
    /// and through no link.
    pub fn write_file(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        crate::write_in_company(&self.root, path, bytes)
    }

    /// Removes a file of the company's, through no link.
    pub fn remove_file(&self, path: &Path) -> Result<()> {
        self.inside().check(path).map_err(io(path))?;
        std::fs::remove_file(path).map_err(io(path))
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

    /// Template names in `.adtwrap\templates`; none when the folder cannot be read.
    pub fn templates(&self) -> Vec<String> {
        self.read_templates().unwrap_or_default()
    }

    /// Template names in `.adtwrap\templates`. A company without the folder has none; a
    /// folder that cannot be read (the share is away, no access) is an error, so that it is
    /// not taken for a company without templates.
    pub fn read_templates(&self) -> Result<Vec<String>> {
        let dir = self.templates_dir();
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && self.root.is_dir() => {
                return Ok(Vec::new());
            }
            Err(e) => return Err(io(&dir)(e)),
        };
        let mut out: Vec<String> = entries
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .collect();
        out.sort_by_key(|n| n.to_ascii_lowercase());
        Ok(out)
    }

    /// Whether `root` is a company folder already: it has `.adtwrap\company.toml`.
    pub fn is_company(root: &Path) -> bool {
        root.join(DIR).join(FILE).is_file()
    }

    /// Opens a company folder that someone has set up, under the name it has there, and
    /// creates nothing: a folder that is not a company is an error, so a mistyped path does
    /// not become an empty company.
    pub fn join(root: &Path) -> Result<Self> {
        if !Self::is_company(root) {
            return Err(Error::Invalid(format!(
                "{} is not a company folder: it has no {DIR}\\{FILE}",
                root.display()
            )));
        }
        let mut c = Self::open("", root)?;
        c.name = shared_name(root, &c.config);
        Ok(c)
    }

    /// Whether `.adtwrap` is a link, through which nothing is written.
    pub fn linked(&self) -> bool {
        std::fs::symlink_metadata(self.meta_dir()).is_ok_and(|m| m.file_type().is_symlink())
    }

    /// Whether this packager may change the company's settings and templates: whether a
    /// file can be made in `.adtwrap`. The folder's permissions decide, and that it is no
    /// link ([`Company::linked`]).
    pub fn writable(&self) -> bool {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let probe = self
            .meta_dir()
            .join(format!(".write-{}-{n}.tmp", std::process::id()));
        let made = self.inside().create_new(&probe).is_ok();
        if made {
            let _ = std::fs::remove_file(&probe);
        }
        made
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
        std::fs::create_dir_all(root).map_err(io(root))?;
        let inside = Inside::new(root);
        for dir in ["templates", "assets"] {
            inside
                .create_dir_all(&root.join(DIR).join(dir))
                .map_err(io(root))?;
        }
        let c = Self::open(name, root)?;
        if !root.join(DIR).join(FILE).is_file() {
            c.save()?;
        }
        Ok(c)
    }
}

/// The name everyone who joins a company folder gets for it: the name in its settings
/// (or, in a folder from before it had one, the company name shown in dialogs), or the
/// folder's own name.
pub fn shared_name(root: &Path, config: &CompanyConfig) -> String {
    [&config.name, &config.company_name]
        .into_iter()
        .filter_map(|n| n.as_deref())
        .map(str::trim)
        .find(|n| !n.is_empty())
        .map(str::to_string)
        .or_else(|| root.file_name()?.to_str().map(str::to_string))
        .unwrap_or_else(|| root.display().to_string())
}

/// A company folder found by [`discover`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Found {
    pub name: String,
    pub root: PathBuf,
    /// How many templates it has.
    pub templates: usize,
    /// Whether this packager may change its settings and templates.
    pub writable: bool,
    /// Whether they cannot be changed because `.adtwrap` is a link.
    pub linked: bool,
    /// Why its settings could not be read, when they could not; it cannot be joined then.
    pub problem: Option<String>,
}

/// A folder with a `.adtwrap` folder in it that cannot be looked into: a company this
/// packager may not read, listed with the reason rather than left out.
fn unreadable_company(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            e.file_name().to_string_lossy().eq_ignore_ascii_case(DIR)
                && e.file_type().is_ok_and(|t| t.is_dir())
                && std::fs::read_dir(e.path()).is_err()
        })
    })
}

/// The company folders in `root`: its subfolders with `.adtwrap\company.toml`, by name, and
/// `root` itself when it is one. This is how a packager new to a team gets the companies
/// to work with, from the one folder they all live in.
pub fn discover(root: &Path) -> Result<Vec<Found>> {
    let found = |dir: &Path| match Company::join(dir) {
        Ok(c) => Found {
            name: c.name.clone(),
            root: dir.to_path_buf(),
            templates: c.templates().len(),
            writable: c.writable(),
            linked: c.linked(),
            problem: None,
        },
        Err(e) => Found {
            name: shared_name(dir, &CompanyConfig::default()),
            root: dir.to_path_buf(),
            templates: 0,
            writable: false,
            linked: false,
            problem: Some(if unreadable_company(dir) {
                format!("its {DIR} folder cannot be opened with this account")
            } else {
                e.to_string()
            }),
        },
    };
    if Company::is_company(root) {
        return Ok(vec![found(root)]);
    }
    let mut out: Vec<Found> = std::fs::read_dir(root)
        .map_err(io(root))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| Company::is_company(p) || unreadable_company(p))
        .map(|p| found(&p))
        .collect();
    out.sort_by_key(|f| f.name.to_lowercase());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rules a company has decided are not given up because its file cannot be read.
    #[test]
    fn only_a_missing_company_file_gives_the_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Contoso");
        std::fs::create_dir_all(&root).unwrap();
        let open = || Company::open("Contoso", &root);
        assert_eq!(open().unwrap().config, CompanyConfig::default());
        let file = root.join(DIR).join(FILE);
        std::fs::create_dir_all(root.join(DIR)).unwrap();
        assert_eq!(open().unwrap().config, CompanyConfig::default());

        std::fs::write(&file, "require_approval = true\n").unwrap();
        assert_eq!(open().unwrap().config.require_approval, Some(true));
        std::fs::write(&file, "require_approval = \n").unwrap();
        assert!(open().is_err());
        // Something else in its place, and a share that is away.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(open().is_err());
        assert!(Company::open("Contoso", &tmp.path().join("away")).is_err());
    }

    #[test]
    fn companies_are_found_in_the_folder_they_share() {
        let dir = tempfile::tempdir().unwrap();
        let contoso = dir.path().join("contoso-packages");
        let mut c = Company::init("x", &contoso).unwrap();
        c.config.name = Some("Contoso Ltd".into());
        c.save().unwrap();
        std::fs::create_dir_all(c.templates_dir().join("quiet")).unwrap();
        Company::init("x", &dir.path().join("Fabrikam")).unwrap();
        // Not companies: a plain folder, and one with the folder but no settings in it.
        std::fs::create_dir_all(dir.path().join("Archive")).unwrap();
        std::fs::create_dir_all(dir.path().join("Half").join(DIR)).unwrap();
        // One whose settings cannot be read is listed with the reason.
        let broken = dir.path().join("Broken");
        std::fs::create_dir_all(broken.join(DIR)).unwrap();
        std::fs::write(broken.join(DIR).join(FILE), "not toml =").unwrap();

        let found = discover(dir.path()).unwrap();
        let names: Vec<&str> = found.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Broken", "Contoso Ltd", "Fabrikam"]);
        assert!(found[0].problem.is_some());
        assert_eq!((found[1].templates, found[1].writable), (1, true));
        assert_eq!(found[1].root, contoso);

        // Pointed at a company itself, that company is what is found.
        assert_eq!(discover(&contoso).unwrap()[0].name, "Contoso Ltd");
        assert!(discover(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn joining_takes_the_shared_name_and_creates_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let typo = dir.path().join("Contso");
        assert!(Company::join(&typo).is_err());
        assert!(!typo.exists());
        std::fs::create_dir_all(&typo).unwrap();
        assert!(Company::join(&typo).is_err());
        assert!(!typo.join(DIR).exists());

        let root = dir.path().join("Contoso");
        Company::init("whatever one packager called it", &root).unwrap();
        assert_eq!(Company::join(&root).unwrap().name, "Contoso");
    }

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
