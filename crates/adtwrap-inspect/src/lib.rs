//! Reads MSI and EXE installers: metadata, framework and silent switches.
//!
//! [`inspect`] works out what a file is and returns everything adtwrap can learn from
//! it without running it. [`suggest`] turns that into a starting project: session values,
//! install and uninstall steps, processes to close and a detection rule, each with a note
//! saying where it came from.

use std::io::Read;
use std::path::Path;

use serde::Serialize;
use sha2::{Digest, Sha256};

/// Most a manifest or summary stream may hold once unpacked.
pub(crate) const MAX_TEXT: u64 = 10 << 20;
/// Most an icon or logo may hold.
pub(crate) const MAX_ICON: u64 = 16 << 20;
/// Most an embedded cabinet or a file inside one may hold.
pub(crate) const MAX_BLOB: u64 = 256 << 20;

/// Reads at most `max` bytes. More than that is an error, so a compressed stream that
/// unpacks to gigabytes cannot fill memory.
pub(crate) fn read_limited(r: impl Read, max: u64) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    r.take(max + 1).read_to_end(&mut out)?;
    if out.len() as u64 > max {
        return Err(std::io::Error::other(format!(
            "the stream is larger than {} MB",
            max >> 20
        )));
    }
    Ok(out)
}

mod exe;
mod framework;
mod icon;
mod msi_file;
mod msix;
#[cfg(windows)]
#[allow(unsafe_code)]
mod sign;
mod suggest;

mod transform;
pub use framework::{Framework, FrameworkOption, by_name as framework_by_name, with_option};
pub use icon::from_ico as ico_to_png;
pub use suggest::{Provenance, is_helper, suggest};
pub use transform::read_transform;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read {0}: {1}")]
    Io(String, std::io::Error),
    #[error("{0} is not an MSI, an MSIX or a Windows executable")]
    Unknown(String),
    #[error("{0} could not be read as an MSI: {1}")]
    Msi(String, String),
    #[error("{0} could not be read as an MSIX: {1}")]
    Msix(String, String),
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallerKind {
    Msi,
    Exe,
    /// An MSIX or APPX package or bundle.
    Msix,
}

/// Who an MSIX package is, as Windows knows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MsixIdentity {
    /// `Identity Name`, e.g. `Contoso.Notes`.
    pub name: String,
    /// The signer's subject, e.g. `CN=Contoso`.
    pub publisher: String,
    /// `Name_PublisherId`, what Intune and `Get-AppxPackage` show.
    pub family_name: String,
    pub version: String,
    pub architectures: Vec<String>,
    /// A framework: installed for the packages that need it, never on its own.
    pub framework: bool,
    /// The packages it needs on the computer.
    pub dependencies: Vec<MsixDependency>,
}

/// A package an MSIX does not start without, usually a framework such as
/// `Microsoft.UI.Xaml.2.8` or `Microsoft.VCLibs.140.00`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MsixDependency {
    pub name: String,
    pub publisher: String,
    pub min_version: String,
}

/// Who the package or bundle at `path` is and what it needs, without its hash and signature.
pub fn msix_identity(path: &Path) -> std::result::Result<MsixIdentity, String> {
    let mut info = InstallerInfo::new(InstallerKind::Msix, path, 0, String::new());
    msix::read(path, &mut info)?;
    info.msix.ok_or_else(|| "it has no identity".into())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Signature {
    pub valid: bool,
    pub signer: Option<String>,
    /// Why the signature is not valid, in Windows' words.
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallerInfo {
    pub kind: InstallerKind,
    pub file_name: String,
    pub size: u64,
    pub sha256: String,
    /// `x86`, `x64` or `arm64`. For an EXE this is the stub's architecture.
    pub arch: Option<String>,
    pub product_name: Option<String>,
    pub product_version: Option<String>,
    pub manufacturer: Option<String>,
    pub product_code: Option<String>,
    pub upgrade_code: Option<String>,
    /// MSI only: the `Template` summary property, e.g. `x64;1033`.
    pub template: Option<String>,
    /// Installer framework for an EXE; `Windows Installer` for an MSI.
    pub framework: Option<&'static Framework>,
    pub signature: Option<Signature>,
    /// Executables the installer carries (MSI File table), for processes to close.
    pub executables: Vec<String>,
    /// MSI only: the shortcuts the Shortcut table creates.
    pub shortcuts: Vec<adtwrap_types::SourceShortcut>,
    /// MSIX only: the package's identity.
    pub msix: Option<MsixIdentity>,
    /// MSI only: the file types it registers.
    pub file_types: Vec<adtwrap_types::SourceFileType>,
    /// MSI only: the public properties in its Property table and their values.
    pub properties: std::collections::BTreeMap<String, String>,
    /// The application icon as PNG, when one could be extracted.
    #[serde(skip)]
    pub icon_png: Option<Vec<u8>>,
    /// Where the icon came from, e.g. `MSI Icon table (ARPPRODUCTICON)`.
    pub icon_source: Option<String>,
    /// Things adtwrap could not decide and the packager should check.
    pub notes: Vec<String>,
}

impl InstallerInfo {
    /// What is known of a file before it is read: its kind, name, size and hash.
    pub fn new(kind: InstallerKind, path: &Path, size: u64, sha256: String) -> Self {
        Self {
            kind,
            file_name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            size,
            sha256,
            arch: None,
            product_name: None,
            product_version: None,
            manufacturer: None,
            product_code: None,
            upgrade_code: None,
            template: None,
            framework: None,
            signature: None,
            executables: Vec::new(),
            shortcuts: Vec::new(),
            file_types: Vec::new(),
            msix: None,
            properties: std::collections::BTreeMap::new(),
            icon_png: None,
            icon_source: None,
            notes: Vec::new(),
        }
    }
}

const OLE_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// `.msix`, `.appx` and their bundles.
fn is_msix_name(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["msix", "appx", "msixbundle", "appxbundle"]
            .iter()
            .any(|x| x.eq_ignore_ascii_case(e))
    })
}

/// Inspects an installer without running it.
pub fn inspect(path: &Path) -> Result<InstallerInfo> {
    let display = path.display().to_string();
    let io = |e| Error::Io(display.clone(), e);
    let mut file = std::fs::File::open(path).map_err(io)?;
    let size = file.metadata().map_err(io)?.len();
    let mut head = [0u8; 8];
    let n = file.read(&mut head).map_err(io)?;
    let sha256 = sha256_file(path).map_err(io)?;

    let mut info = if n == 8 && head == OLE_MAGIC {
        let mut info = InstallerInfo::new(InstallerKind::Msi, path, size, sha256);
        msi_file::read(path, &mut info).map_err(|e| Error::Msi(display.clone(), e))?;
        info
    } else if n >= 2 && &head[..2] == b"PK" && is_msix_name(path) {
        let mut info = InstallerInfo::new(InstallerKind::Msix, path, size, sha256);
        msix::read(path, &mut info).map_err(|e| Error::Msix(display.clone(), e))?;
        info
    } else if n >= 2 && &head[..2] == b"MZ" {
        let mut info = InstallerInfo::new(InstallerKind::Exe, path, size, sha256);
        exe::read(path, size, &mut info).map_err(io)?;
        info
    } else {
        return Err(Error::Unknown(display));
    };

    #[cfg(windows)]
    {
        info.signature = sign::verify(path);
    }
    if info.signature.as_ref().is_some_and(|s| !s.valid) {
        info.notes
            .push("The installer's signature is not valid.".into());
    }
    Ok(info)
}

/// Authenticode status of any file. `None` when it is not signed (or on other systems).
pub fn verify_signature(path: &Path) -> Option<Signature> {
    #[cfg(windows)]
    {
        sign::verify(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}
