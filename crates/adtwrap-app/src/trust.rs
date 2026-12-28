//! Where a company's settings send the packager's sign-in, and which certificate they sign
//! with, confirmed by each packager.
//!
//! `company.toml` lies on a share the whole team writes to. Someone who changes the SignServer
//! address there gets the password typed for it, the site server and the content share are
//! signed in to with the packager's Windows account, and the certificate is one of the
//! packager's own. So each packager confirms these values once, and again when they change.
//! What was confirmed is kept in `%APPDATA%\adtwrap\trusted.json`, which only they can write.

use std::collections::BTreeMap;
use std::path::PathBuf;

use adtwrap_workspace::Company;
use adtwrap_workspace::company::SigningMethod;
use serde::{Deserialize, Serialize};

use crate::{Error, Result, io};

/// A setting that is confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Setting {
    SignServer,
    Certificate,
    SiteServer,
    ContentShare,
}

impl Setting {
    pub const ALL: [Self; 4] = [
        Self::SignServer,
        Self::Certificate,
        Self::SiteServer,
        Self::ContentShare,
    ];
    /// What a build that is signed goes by.
    pub const SIGNING: [Self; 2] = [Self::SignServer, Self::Certificate];
    /// What reading the Configuration Manager site goes by.
    pub const SITE: [Self; 1] = [Self::SiteServer];
    /// What publishing to Configuration Manager goes by.
    pub const PUBLISH: [Self; 2] = [Self::SiteServer, Self::ContentShare];

    /// For people.
    pub fn title(self) -> &'static str {
        match self {
            Self::SignServer => "SignServer, which gets your user name and password",
            Self::Certificate => "Signing certificate (thumbprint)",
            Self::SiteServer => "Configuration Manager site server",
            Self::ContentShare => "Configuration Manager content share",
        }
    }

    /// The company's value, when it has one that is used.
    fn value(self, company: &Company) -> Option<String> {
        let signing = &company.config.signing;
        let sccm = &company.config.sccm;
        let set = |v: &Option<String>| {
            v.as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        match self {
            Self::SignServer if signing.method == SigningMethod::SignServer => {
                let url = set(&signing.signserver_url)?;
                Some(match set(&signing.signserver_worker) {
                    Some(w) => format!("{url} (worker {w})"),
                    None => url,
                })
            }
            Self::Certificate if signing.method == SigningMethod::Thumbprint => {
                let hex: String = set(&signing.thumbprint)?
                    .chars()
                    .filter(char::is_ascii_hexdigit)
                    .collect();
                Some(hex.to_ascii_uppercase())
            }
            Self::SignServer | Self::Certificate => None,
            Self::SiteServer => set(&sccm.site_server).map(|v| v.to_ascii_lowercase()),
            Self::ContentShare => set(&sccm.content_share).map(|v| v.to_ascii_lowercase()),
        }
    }
}

/// A value the packager has not confirmed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pending {
    pub setting: Setting,
    /// The one confirmed before, when it was another.
    pub before: Option<String>,
    pub value: String,
}

impl std::fmt::Display for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // On one line, whatever is in the company's file.
        let line = |s: &str| {
            s.chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>()
        };
        write!(f, "{}: {}", self.setting.title(), line(&self.value))?;
        match &self.before {
            Some(b) => write!(f, " (before: {})", line(b)),
            None => Ok(()),
        }
    }
}

/// Per company folder, what was confirmed.
type Confirmed = BTreeMap<String, BTreeMap<Setting, String>>;

#[cfg(not(test))]
fn file(_: &Company) -> PathBuf {
    adtwrap_workspace::app_data().join("trusted.json")
}
/// In a test, the test's own folder.
#[cfg(test)]
fn file(company: &Company) -> PathBuf {
    company.root.join("trusted.json")
}

fn key(company: &Company) -> String {
    company
        .root
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_lowercase()
}

/// A file that is not there or cannot be read confirms nothing.
fn read(company: &Company) -> Confirmed {
    std::fs::read_to_string(file(company))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Which of `settings` this packager has not confirmed as they are now.
pub fn pending(company: &Company, settings: &[Setting]) -> Vec<Pending> {
    let all = read(company);
    let confirmed = all.get(&key(company));
    settings
        .iter()
        .filter_map(|&setting| {
            let value = setting.value(company)?;
            let before = confirmed.and_then(|c| c.get(&setting)).cloned();
            (before.as_ref() != Some(&value)).then_some(Pending {
                setting,
                before,
                value,
            })
        })
        .collect()
}

/// Keeps `shown`, the values the packager said yes to.
pub fn confirm(company: &Company, shown: &[Pending]) -> Result<()> {
    let mut all = read(company);
    let own = all.entry(key(company)).or_default();
    for p in shown {
        own.insert(p.setting, p.value.clone());
    }
    let path = file(company);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io(dir))?;
    }
    let text = serde_json::to_string_pretty(&all).expect("confirmed values serialise");
    adtwrap_core::write_atomic(&path, text.as_bytes()).map_err(io(&path))
}

/// Refuses to go on while any of `settings` is not confirmed.
pub(crate) fn require(company: &Company, settings: &[Setting]) -> Result<()> {
    let pending = pending(company, settings);
    if pending.is_empty() {
        return Ok(());
    }
    let list: Vec<String> = pending.iter().map(ToString::to_string).collect();
    Err(Error::Other(format!(
        "you have not confirmed these settings of {}, which anyone who can write in the company folder can change:\n{}\nConfirm them in the window, or with: adtwrap company trust \"{}\" --accept",
        company.name,
        list.join("\n"),
        company.name
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_value_is_confirmed_again() {
        let tmp = tempfile::tempdir().unwrap();
        let mut c = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        // Nothing set, nothing to confirm.
        assert!(require(&c, &Setting::ALL).is_ok());

        c.config.sccm.site_server = Some("CM01".into());
        c.config.signing.method = SigningMethod::Thumbprint;
        c.config.signing.thumbprint = Some("ab cd".into());
        // An address that is not used is not asked about.
        c.config.signing.signserver_url = Some("https://old.example.com".into());
        let shown = pending(&c, &Setting::ALL);
        assert_eq!(shown.len(), 2, "{shown:?}");
        let err = require(&c, &Setting::SITE).unwrap_err().to_string();
        assert!(err.contains("site server: cm01"), "{err}");
        confirm(&c, &shown).unwrap();
        assert!(require(&c, &Setting::ALL).is_ok());

        // The same value written another way is the same; another one is not.
        c.config.sccm.site_server = Some("cm01 ".into());
        c.config.signing.thumbprint = Some("ABCD".into());
        assert!(require(&c, &Setting::ALL).is_ok());
        c.config.sccm.site_server = Some("evil\nserver".into());
        let err = require(&c, &Setting::PUBLISH).unwrap_err().to_string();
        assert!(err.contains("evil server (before: cm01)"), "{err}");
        assert!(require(&c, &Setting::SIGNING).is_ok());

        // Confirmed for one company folder only, and a damaged file confirms nothing.
        std::fs::write(file(&c), "{").unwrap();
        assert_eq!(pending(&c, &Setting::ALL).len(), 2);
    }
}
