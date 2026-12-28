//! Companies, the Vendor\App\Version folder structure, settings and templates.
//!
//! ```text
//! <company root>\
//! ├── .adtwrap\company.toml, templates\, assets\, index.json
//! └── <Vendor>\<Application>\<Version>\
//!     ├── Documentation\   NOTES.md, PACKAGING-REPORT.md, CHANGELOG.md, README-DEPLOY.md
//!     ├── Project\         adtwrap.toml, Files\, SupportFiles\, Assets\
//!     └── Release\         PSADT\, Intune\, Detection\
//! ```

use std::path::{Path, PathBuf};

pub mod approval;
pub mod clock;
pub mod company;
pub mod defaults;
pub mod extensions;
pub mod index;
pub mod lock;
pub mod package;
pub mod recent;
pub mod secret;
pub mod settings;
pub mod template;

pub use company::Company;
pub use defaults::PackageDefaults;
pub use package::PackagePath;
pub use settings::Settings;
pub use template::Template;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}: {1}")]
    Io(String, std::io::Error),
    #[error("{0} is not valid: {1}")]
    Parse(String, String),
    #[error("{0} already exists")]
    Exists(String),
    #[error("{0}")]
    Invalid(String),
    #[error("{by} has had this package open since {since} on {machine}")]
    Locked {
        by: String,
        machine: String,
        since: String,
    },
    /// The lock this window held was taken over (by whom, when known) or removed.
    #[error("{}", lost(.0.as_deref()))]
    LockLost(Option<Box<lock::LockInfo>>),
    #[error(transparent)]
    Core(#[from] adtwrap_core::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

fn lost(by: Option<&lock::LockInfo>) -> String {
    match by {
        Some(l) => format!(
            "{} took this package over on {}; it is read-only here now",
            l.user, l.machine
        ),
        None => "the lock on this package was removed; it is read-only here now".into(),
    }
}

pub(crate) fn io(what: impl AsRef<Path>) -> impl FnOnce(std::io::Error) -> Error {
    let what = what.as_ref().display().to_string();
    move |e| Error::Io(what, e)
}

pub(crate) fn read_toml<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let text = std::fs::read_to_string(path).map_err(io(path))?;
    toml::from_str(&text).map_err(|e| Error::Parse(path.display().to_string(), e.to_string()))
}

pub(crate) fn write_toml<T: serde::Serialize>(path: &Path, value: &T, header: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(io(parent))?;
    }
    adtwrap_core::write_atomic(path, toml_text(value, header).as_bytes()).map_err(io(path))
}

pub(crate) fn toml_text<T: serde::Serialize>(value: &T, header: &str) -> String {
    let body = toml::to_string_pretty(value).expect("settings serialise");
    format!("{header}\n\n{body}")
}

/// Writes a file in the company folder at `root`, and the folders on the way to it, whole
/// or not at all and through no link.
pub(crate) fn write_in_company(root: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    let inside = adtwrap_core::Inside::new(root);
    if let Some(dir) = path.parent() {
        inside.create_dir_all(dir).map_err(io(dir))?;
    }
    inside.write(path, bytes).map_err(io(path))
}

/// A Vendor, Application or Version folder name. Characters Windows does not allow
/// become `_`; trailing dots and spaces go, since Windows strips them silently.
pub fn folder_name(s: &str) -> Result<String> {
    let cleaned: String = s
        .trim()
        .chars()
        .map(|c| {
            if r#"<>:"/\|?*"#.contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim_end_matches(['.', ' ']).to_string();
    let reserved = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        return Err(Error::Invalid(format!(
            "`{s}` cannot be used as a folder name"
        )));
    }
    if reserved.iter().any(|r| r.eq_ignore_ascii_case(&cleaned)) {
        return Err(Error::Invalid(format!(
            "`{s}` is a reserved name on Windows"
        )));
    }
    Ok(cleaned)
}

/// `%APPDATA%\adtwrap`, unless `ADTWRAP_SETTINGS_DIR` names a scratch folder for a trial.
pub fn app_data() -> PathBuf {
    if let Some(dir) = std::env::var_os("ADTWRAP_SETTINGS_DIR").filter(|d| !d.is_empty()) {
        return dir.into();
    }
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("adtwrap")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names() {
        assert_eq!(folder_name("Notepad++ Team").unwrap(), "Notepad++ Team");
        assert_eq!(
            folder_name("Acme: Tools/Utils").unwrap(),
            "Acme_ Tools_Utils"
        );
        assert_eq!(folder_name(" 7-Zip. ").unwrap(), "7-Zip");
        assert!(
            folder_name("..").is_err()
                && folder_name("con").is_err()
                && folder_name("lpt9").is_err()
                && folder_name("  ").is_err()
        );
    }
}
