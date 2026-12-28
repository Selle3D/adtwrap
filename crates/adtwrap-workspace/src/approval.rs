//! `Documentation\approval.json`: who approved which build of a package. An approval holds
//! the SHA-256 of the build's manifest, which lists every file of the release with its own
//! SHA-256, so a new build or a changed file is no longer approved.
//!
//! Where the company requires approvals, `approval.json.p7s` beside it is the reviewer's
//! signature over the file's exact bytes. Nothing here checks it: what is read here is what
//! the file says, and `adtwrap-app` decides whether it counts.

use serde::{Deserialize, Serialize};

use crate::package::PackagePath;
use crate::{Result, io};

pub const FILE: &str = "approval.json";
pub const SIGNATURE: &str = "approval.json.p7s";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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
    /// What a signed approval is for: that it is one, the company's id and the package
    /// (`Vendor\App\Version`), so that it counts for nothing else.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub format: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub company_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub package: String,
}

impl Approval {
    /// "A. Selle on 2026-11-19".
    pub fn short(&self) -> String {
        format!("{} on {}", self.by, self.at.get(..10).unwrap_or(&self.at))
    }
}

/// The approval recorded for `package`, valid or not.
pub fn read(package: &PackagePath) -> Option<Approval> {
    read_bytes(package).map(|(a, _)| a)
}

/// [`read`], with the bytes it was read from, which are what a signature covers.
pub fn read_bytes(package: &PackagePath) -> Option<(Approval, Vec<u8>)> {
    let bytes = std::fs::read(package.documentation().join(FILE)).ok()?;
    Some((serde_json::from_slice(&bytes).ok()?, bytes))
}

/// The signature beside the approval, when there is one.
pub fn read_signature(package: &PackagePath) -> Option<Vec<u8>> {
    std::fs::read(package.documentation().join(SIGNATURE)).ok()
}

/// The approval as it is written, and signed.
pub fn to_bytes(a: &Approval) -> Vec<u8> {
    serde_json::to_vec_pretty(a).expect("approval serialises")
}

/// Writes an approval without a signature; one from an earlier approval is removed.
pub fn write(package: &PackagePath, a: &Approval) -> Result<()> {
    write_signed(package, &to_bytes(a), None)
}

/// Writes the approval `bytes` and the `signature` over them.
pub fn write_signed(package: &PackagePath, bytes: &[u8], signature: Option<&[u8]>) -> Result<()> {
    let dir = package.documentation();
    std::fs::create_dir_all(&dir).map_err(io(&dir))?;
    let sig = dir.join(SIGNATURE);
    match signature {
        Some(s) => std::fs::write(&sig, s).map_err(io(&sig))?,
        None => match std::fs::remove_file(&sig) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(&sig)(e)),
            _ => {}
        },
    }
    let path = dir.join(FILE);
    std::fs::write(&path, bytes).map_err(io(&path))
}
