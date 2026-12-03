//! `Documentation\approval.json`: who approved which build of a package. An approval holds
//! the SHA-256 of the build's manifest, which lists every file of the release with its own
//! SHA-256, so a new build or a changed file is no longer approved.

use serde::{Deserialize, Serialize};

use crate::package::PackagePath;
use crate::{Result, io};

pub const FILE: &str = "approval.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    /// Who approved it.
    pub by: String,
    /// When, RFC 3339.
    pub at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The SHA-256 of `Release\Detection\adtwrap-manifest.json` that was approved.
    pub manifest_sha256: String,
    /// Who built what was approved, and when (the manifest's `packager` and `built_at`).
    pub built_by: String,
    pub built_at: String,
    /// The Windows accounts that approved and built it, read from the process token.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub account: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub built_account: String,
}

impl Approval {
    /// "A. Selle on 2026-11-19".
    pub fn short(&self) -> String {
        format!("{} on {}", self.by, self.at.get(..10).unwrap_or(&self.at))
    }
}

/// The approval recorded for `package`, valid or not.
pub fn read(package: &PackagePath) -> Option<Approval> {
    let text = std::fs::read_to_string(package.documentation().join(FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn write(package: &PackagePath, a: &Approval) -> Result<()> {
    let path = package.documentation().join(FILE);
    std::fs::create_dir_all(package.documentation()).map_err(io(package.documentation()))?;
    std::fs::write(
        &path,
        serde_json::to_string_pretty(a).expect("approval serialises"),
    )
    .map_err(io(&path))
}
