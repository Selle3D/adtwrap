//! Acquires the PSAppDeployToolkit toolkit from the local module or a verified download.
//!
//! Either way the result is the same folder, cached per version under
//! `%LOCALAPPDATA%\adtwrap-cache\psadt\<version>`: the layout `New-ADTTemplate -Version 4`
//! writes, which is also the content of the release's `PSAppDeployToolkit_Template_v4.zip`.
//! A cached toolkit is used as it is, so a build after the first one needs no network and
//! no PowerShell.
//!
//! Every toolkit is checked before it is cached: the module manifest and the launcher
//! must carry valid Authenticode signatures, and a download must match the SHA256 digest
//! GitHub publishes for the asset.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const RELEASES: &str =
    "https://api.github.com/repos/PSAppDeployToolkit/PSAppDeployToolkit/releases";
const ASSET: &str = "PSAppDeployToolkit_Template_v4.zip";
const MARKER: &str = ".adtwrap-toolkit.json";
const MODULE: &str = "PSAppDeployToolkit";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}: {1}")]
    Io(String, std::io::Error),
    #[error("PSAppDeployToolkit {0} is not installed as a PowerShell module")]
    NoLocalModule(String),
    #[error("New-ADTTemplate failed: {0}")]
    Template(String),
    #[error("download failed: {0}")]
    Download(String),
    #[error("verification failed: {0}")]
    Verify(String),
    #[error("PSAppDeployToolkit {0} is not cached and could not be fetched: {1}")]
    Unavailable(String, String),
}

pub type Result<T> = std::result::Result<T, Error>;

fn io(what: impl std::fmt::Display) -> impl FnOnce(std::io::Error) -> Error {
    let what = what.to_string();
    move |e| Error::Io(what, e)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    /// Cache, then the local module, then a download.
    #[default]
    Auto,
    /// Cache, then the local module. Never touches the network.
    LocalModule,
    /// Cache, then a verified download.
    Download,
}

/// A toolkit ready to copy into a package.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Toolkit {
    pub version: String,
    #[serde(skip)]
    pub dir: PathBuf,
    /// `local module` or `GitHub release`.
    pub source: String,
    pub signer: Option<String>,
    pub sha256: Option<String>,
    pub acquired: String,
}

impl Toolkit {
    pub fn script_template(&self) -> PathBuf {
        self.dir.join("Invoke-AppDeployToolkit.ps1")
    }
}

/// `%LOCALAPPDATA%\adtwrap-cache`.
pub fn default_cache() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("adtwrap-cache")
}

fn version_dir(cache: &Path, version: &str) -> PathBuf {
    cache.join("psadt").join(version)
}

/// The toolkit for `version`, acquiring and caching it when needed.
pub fn acquire(version: &str, source: Source, cache: &Path, now: &str) -> Result<Toolkit> {
    if let Some(t) = cached(cache, version) {
        return Ok(t);
    }
    let local = || -> Result<Toolkit> {
        let psd1 =
            find_local_module(version).ok_or_else(|| Error::NoLocalModule(version.into()))?;
        install(cache, version, now, "local module", None, |tmp| {
            from_local_module(&psd1, tmp)
        })
    };
    let download = || -> Result<Toolkit> {
        let (url, digest) = release_asset(version)?;
        install(
            cache,
            version,
            now,
            "GitHub release",
            digest.clone(),
            |tmp| from_download(&url, digest.as_deref(), tmp),
        )
    };
    match source {
        Source::LocalModule => local(),
        Source::Download => download(),
        Source::Auto => local().or_else(|local_err| {
            download().map_err(|dl_err| {
                Error::Unavailable(version.into(), format!("{local_err}; {dl_err}"))
            })
        }),
    }
}

/// A toolkit already in the cache, if complete.
pub fn cached(cache: &Path, version: &str) -> Option<Toolkit> {
    let dir = version_dir(cache, version);
    let marker = std::fs::read_to_string(dir.join(MARKER)).ok()?;
    let mut t: Toolkit = serde_json::from_str(&marker).ok()?;
    let complete = dir.join("Invoke-AppDeployToolkit.ps1").is_file()
        && dir.join(MODULE).join(format!("{MODULE}.psd1")).is_file();
    complete.then(|| {
        t.dir = dir;
        t
    })
}

/// Versions in the cache, newest first.
pub fn cached_versions(cache: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(cache.join("psadt"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|v| cached(cache, v).is_some())
        .collect();
    sort_versions(&mut out);
    out
}

/// Versions of the module installed for Windows PowerShell or PowerShell 7, newest first.
pub fn local_module_versions() -> Vec<String> {
    let mut out: Vec<String> = module_roots()
        .into_iter()
        .flat_map(|root| {
            std::fs::read_dir(root.join(MODULE))
                .into_iter()
                .flatten()
                .flatten()
        })
        .filter(|e| e.path().join(format!("{MODULE}.psd1")).is_file())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    sort_versions(&mut out);
    out.dedup();
    out
}

fn sort_versions(v: &mut [String]) {
    let key = |s: &String| {
        s.split('.')
            .map(|p| p.parse::<u32>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    v.sort_by_key(|s| std::cmp::Reverse(key(s)));
}

fn module_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = std::env::var_os("PSModulePath")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    // PSModulePath of the current process may lack the Windows PowerShell user folder
    // (OneDrive-redirected Documents, or a PowerShell 7 parent).
    let docs = known_documents();
    for sub in ["WindowsPowerShell\\Modules", "PowerShell\\Modules"] {
        if let Some(d) = &docs {
            roots.push(d.join(sub));
        }
    }
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        roots.push(PathBuf::from(&pf).join("WindowsPowerShell\\Modules"));
        roots.push(PathBuf::from(&pf).join("PowerShell\\Modules"));
    }
    roots.dedup();
    roots
}

fn known_documents() -> Option<PathBuf> {
    // OneDrive moves Documents; both locations are worth a look.
    let profile = PathBuf::from(std::env::var_os("USERPROFILE")?);
    let onedrive = std::env::var_os("OneDrive").map(|o| PathBuf::from(o).join("Documents"));
    onedrive
        .filter(|p| p.is_dir())
        .or_else(|| Some(profile.join("Documents")))
}

fn find_local_module(version: &str) -> Option<PathBuf> {
    module_roots()
        .into_iter()
        .map(|root| {
            root.join(MODULE)
                .join(version)
                .join(format!("{MODULE}.psd1"))
        })
        .find(|p| p.is_file())
}

/// Builds the toolkit in a scratch folder next to the cache, verifies it, then moves it
/// into place, so a half-written toolkit is never mistaken for a cached one.
fn install(
    cache: &Path,
    version: &str,
    now: &str,
    source: &str,
    sha256: Option<String>,
    fill: impl FnOnce(&Path) -> Result<()>,
) -> Result<Toolkit> {
    let target = version_dir(cache, version);
    let tmp = cache
        .join("psadt")
        .join(format!(".{version}.{}.tmp", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(io(tmp.display()))?;
    let result = (|| {
        fill(&tmp)?;
        let signer = verify_toolkit(&tmp)?;
        let toolkit = Toolkit {
            version: version.into(),
            dir: target.clone(),
            source: source.into(),
            signer,
            sha256,
            acquired: now.into(),
        };
        let marker = serde_json::to_string_pretty(&toolkit).expect("serialises");
        std::fs::write(tmp.join(MARKER), marker).map_err(io("toolkit marker"))?;
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&tmp, &target).map_err(io(target.display()))?;
        Ok(toolkit)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    result
}

/// The module manifest and the launcher must both be validly signed by the same signer.
fn verify_toolkit(dir: &Path) -> Result<Option<String>> {
    let required = [
        dir.join("Invoke-AppDeployToolkit.ps1"),
        dir.join(MODULE).join(format!("{MODULE}.psd1")),
    ];
    for f in &required {
        if !f.is_file() {
            return Err(Error::Verify(format!("{} is missing", f.display())));
        }
    }
    if !cfg!(windows) {
        return Ok(None);
    }
    let mut signer = None;
    for f in [
        dir.join(MODULE).join(format!("{MODULE}.psd1")),
        dir.join(MODULE).join(format!("{MODULE}.psm1")),
        dir.join("Invoke-AppDeployToolkit.exe"),
    ] {
        let sig = adtwrap_inspect::verify_signature(&f)
            .ok_or_else(|| Error::Verify(format!("{} is not signed", f.display())))?;
        if !sig.valid {
            return Err(Error::Verify(format!("{}: {}", f.display(), sig.status)));
        }
        match (&signer, sig.signer) {
            (None, s) => signer = s,
            (Some(a), Some(b)) if *a != b => {
                return Err(Error::Verify(format!(
                    "{} is signed by {b}, not {a}",
                    f.display()
                )));
            }
            _ => {}
        }
    }
    Ok(signer)
}

/// Runs `New-ADTTemplate` from a specific module manifest, with no profile and no
/// prompts. The command is passed encoded, so paths need no shell quoting.
fn from_local_module(psd1: &Path, dest: &Path) -> Result<()> {
    // Every character PowerShell takes as a single quote is doubled, typographic ones too.
    let q = |p: &Path| {
        p.display()
            .to_string()
            .chars()
            .fold(String::new(), |mut s, c| {
                if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
                    s.push(c);
                }
                s.push(c);
                s
            })
    };
    let name = "template";
    let script = format!(
        "$ErrorActionPreference = 'Stop'; Import-Module -Name '{}' -Force; New-ADTTemplate -Destination '{}' -Name '{name}' -Version 4",
        q(psd1),
        q(dest)
    );
    let encoded = encode_command(&script);
    let out = adtwrap_process::powershell_command()
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded,
        ])
        .output()
        .map_err(io("powershell.exe"))?;
    if !out.status.success() {
        return Err(Error::Template(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    // New-ADTTemplate writes into <dest>\<name>; lift it up one level.
    let made = dest.join(name);
    for entry in std::fs::read_dir(&made).map_err(io(made.display()))? {
        let entry = entry.map_err(io(made.display()))?;
        std::fs::rename(entry.path(), dest.join(entry.file_name()))
            .map_err(io(entry.path().display()))?;
    }
    std::fs::remove_dir(&made).map_err(io(made.display()))?;
    Ok(())
}

/// A script for `powershell.exe -EncodedCommand`: UTF-16LE, base64.
pub fn encode_command(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64(&bytes)
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[derive(Deserialize)]
struct Release {
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(120)))
        .build()
        .into()
}

/// The template asset's URL and SHA256 for a release.
fn release_asset(version: &str) -> Result<(String, Option<String>)> {
    let url = format!("{RELEASES}/tags/{version}");
    let body = agent()
        .get(&url)
        .header("User-Agent", "adtwrap")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| Error::Download(format!("{url}: {e}")))?
        .body_mut()
        .read_to_string()
        .map_err(|e| Error::Download(e.to_string()))?;
    let release: Release = serde_json::from_str(&body)
        .map_err(|e| Error::Download(format!("unexpected release data: {e}")))?;
    let asset = release
        .assets
        .into_iter()
        .find(|a| a.name == ASSET)
        .ok_or_else(|| Error::Download(format!("release {version} has no {ASSET}")))?;
    let digest = asset
        .digest
        .and_then(|d| d.strip_prefix("sha256:").map(str::to_ascii_lowercase));
    Ok((asset.browser_download_url, digest))
}

fn from_download(url: &str, sha256: Option<&str>, dest: &Path) -> Result<()> {
    let bytes = agent()
        .get(url)
        .header("User-Agent", "adtwrap")
        .call()
        .map_err(|e| Error::Download(format!("{url}: {e}")))?
        .body_mut()
        .with_config()
        .limit(200 << 20)
        .read_to_vec()
        .map_err(|e| Error::Download(e.to_string()))?;
    let actual: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    match sha256 {
        Some(expected) if expected != actual => {
            return Err(Error::Verify(format!(
                "{ASSET} has SHA256 {actual}, GitHub publishes {expected}"
            )));
        }
        Some(_) => {}
        // Older releases carry no digest; Authenticode still has to pass.
        None => {}
    }
    unzip(&bytes, dest)
}

/// Extracts a zip, refusing any entry that would land outside `dest`.
pub fn unzip(bytes: &[u8], dest: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| Error::Download(format!("not a zip: {e}")))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| Error::Download(e.to_string()))?;
        let Some(rel) = entry.enclosed_name() else {
            let name = entry
                .name()
                .map(|n| n.to_string())
                .unwrap_or_else(|_| format!("entry {i}"));
            return Err(Error::Verify(format!("unsafe path in archive: {name}")));
        };
        let out = dest.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out).map_err(io(out.display()))?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(io(parent.display()))?;
        }
        let mut file = std::fs::File::create(&out).map_err(io(out.display()))?;
        std::io::copy(&mut entry, &mut file).map_err(io(out.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_reference() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn versions_sort_numerically() {
        let mut v = vec!["4.1.10".to_string(), "4.1.8".into(), "4.0.6".into()];
        sort_versions(&mut v);
        assert_eq!(v, ["4.1.10", "4.1.8", "4.0.6"]);
    }

    #[test]
    fn zip_slip_is_refused() {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            w.start_file("../evil.txt", zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut w, b"x").unwrap();
            w.finish().unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            unzip(buf.get_ref(), dir.path()),
            Err(Error::Verify(_))
        ));
    }

    /// Builds the 4.1.8 toolkit from the locally installed module, when there is one.
    #[test]
    fn local_module_round_trip() {
        if find_local_module("4.1.8").is_none() {
            eprintln!("PSAppDeployToolkit 4.1.8 is not installed; skipped");
            return;
        }
        let cache = tempfile::tempdir().unwrap();
        let t = acquire("4.1.8", Source::LocalModule, cache.path(), "2026-10-17").unwrap();
        assert_eq!(t.source, "local module");
        assert!(t.script_template().is_file());
        assert!(
            t.signer
                .as_deref()
                .unwrap_or_default()
                .contains("Patch My PC"),
            "{:?}",
            t.signer
        );
        let again = cached(cache.path(), "4.1.8").unwrap();
        assert_eq!(again.signer, t.signer);
        assert_eq!(cached_versions(cache.path()), ["4.1.8"]);
    }

    /// Network test: `ADTWRAP_TEST_DOWNLOAD=1 cargo test -p adtwrap-psadt download`.
    #[test]
    fn download_round_trip() {
        if std::env::var_os("ADTWRAP_TEST_DOWNLOAD").is_none() {
            return;
        }
        let cache = tempfile::tempdir().unwrap();
        let t = acquire("4.1.8", Source::Download, cache.path(), "2026-10-17").unwrap();
        assert_eq!(t.source, "GitHub release");
        assert_eq!(
            t.sha256.as_deref(),
            Some("50cb8d32973fc7648060a48cad63912ecb5caca5a70754f37e83aa06bd380283")
        );
        assert!(t.signer.is_some());
    }
}
