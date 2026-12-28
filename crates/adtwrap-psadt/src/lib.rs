//! Acquires the PSAppDeployToolkit toolkit from the local module or a verified download.
//!
//! Either way the result is the same folder, cached per version under
//! `%LOCALAPPDATA%\adtwrap-cache\psadt\<version>`: the layout `New-ADTTemplate -Version 4`
//! writes, which is also the content of the release's `PSAppDeployToolkit_Template_v4.zip`.
//! A cached toolkit needs no network and no PowerShell on later builds, but it is checked
//! against the SHA-256 of every file recorded when it was verified, so a cache someone
//! changed since (the folder may be shared) stops the build. That record is the packager's
//! own, under `%LOCALAPPDATA%\adtwrap\verified-toolkits`, never in the cache: whoever can
//! change the cache could change a record kept beside it. A cached toolkit the packager has
//! no record of (one a colleague fetched, or one from before records) is fetched and
//! verified again. A new toolkit is built, verified and hashed in the packager's own folder
//! before a copy goes into the cache, and a build reads every file it takes from the cache
//! once, checked against the record as it reads it ([`Toolkit::read_verified`]).
//!
//! Every toolkit is checked before it is cached: every script and binary in the module
//! folder and the launcher must carry a valid Authenticode signature, the toolkit's own
//! files signed by its known publisher ([`PSADT_SIGNERS`]), and a download must match the
//! SHA256 digest GitHub publishes for the asset. The template's script, config and strings
//! are unsigned by design (they are meant to be changed); their hashes guard them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const RELEASES: &str =
    "https://api.github.com/repos/PSAppDeployToolkit/PSAppDeployToolkit/releases";
const ASSET: &str = "PSAppDeployToolkit_Template_v4.zip";
const MARKER: &str = ".adtwrap-toolkit.json";
const MODULE: &str = "PSAppDeployToolkit";

/// Who signs PSAppDeployToolkit's own files (the module and the launcher). A toolkit signed
/// by anyone else is refused even with a valid signature: the module runs as SYSTEM on every
/// client a package reaches.
pub const PSADT_SIGNERS: &[&str] = &["Patch My PC, LLC"];

/// Files that carry Authenticode signatures.
const SIGNED_KINDS: &[&str] = &["ps1", "psm1", "psd1", "ps1xml", "dll", "exe"];

/// The kinds of files the module has without a signature, none of which it runs or loads.
/// Every other file in the module folder must be signed (a `.config` has its own check), not
/// only [`SIGNED_KINDS`]: the module loads `PSADT*.dll`, which Windows also finds as `x.dllx`
/// or `x.d ll`, through their short names.
const UNSIGNED_MODULE_KINDS: &[&str] =
    &["txt", "png", "pdb", "xml", "admx", "adml", "cer", "lesser"];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}: {1}")]
    Io(String, std::io::Error),
    #[error("\"{0}\" is not a PSAppDeployToolkit version: it has to be a folder name, not a path")]
    Version(String),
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
    /// SHA-256 of every file, by path relative to the toolkit folder (`/` separated),
    /// recorded when the toolkit was verified. From [`acquire`], the packager's own record,
    /// never the cache's marker.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, String>,
}

impl Toolkit {
    /// The bytes of the toolkit file `rel` (relative to `dir`), read once and checked
    /// against [`Toolkit::files`]: a file not listed there, or that reads differently now,
    /// is refused. Use these bytes, never the file read again: the cache may be shared, and
    /// whoever can write to it could change the file between the check and a second read.
    pub fn read_verified(&self, rel: &Path) -> Result<Vec<u8>> {
        let path = self.dir.join(rel);
        let Some(expected) = self.files.get(&file_key(rel)) else {
            return Err(Error::Verify(format!(
                "{} is not one of the files of the verified PSAppDeployToolkit {}",
                path.display(),
                self.version
            )));
        };
        let bytes = std::fs::read(&path).map_err(io(path.display()))?;
        if hex(&Sha256::digest(&bytes)) != *expected {
            return Err(Error::Verify(format!(
                "{} changed after PSAppDeployToolkit {} was verified; remove {} so the toolkit is fetched and verified again",
                path.display(),
                self.version,
                self.dir.display()
            )));
        }
        Ok(bytes)
    }
}

/// The key of a file in [`Toolkit::files`]: its path relative to the toolkit folder, `/`
/// separated.
fn file_key(rel: &Path) -> String {
    rel.to_string_lossy().replace('\\', "/")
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

/// Whether `version` names one folder, as it does in the cache and in the module folders. It
/// may come from a company's shared settings, and joined to a folder a path would lead out of
/// it: to a module of someone else's, which would be imported, or to another computer.
fn is_folder_name(version: &str) -> bool {
    !version.contains(['/', '\\', ':', '\0']) && !version.chars().all(|c| matches!(c, '.' | ' '))
}

/// Where the packager's records of verified toolkits are kept: per user, whatever cache
/// folder the settings name. A new toolkit is built and verified here too.
pub fn records_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("adtwrap")
        .join("verified-toolkits")
}

/// The toolkit for `version`, acquiring and caching it when needed.
pub fn acquire(version: &str, source: Source, cache: &Path, now: &str) -> Result<Toolkit> {
    acquire_with(version, source, cache, &records_dir(), now)
}

fn acquire_with(
    version: &str,
    source: Source,
    cache: &Path,
    records: &Path,
    now: &str,
) -> Result<Toolkit> {
    if !is_folder_name(version) {
        return Err(Error::Version(version.into()));
    }
    if let Some(t) = checked_cache(cache, records, version)? {
        return Ok(t);
    }
    let local = || -> Result<Toolkit> {
        let psd1 =
            find_local_module(version).ok_or_else(|| Error::NoLocalModule(version.into()))?;
        install(cache, records, version, now, "local module", None, |tmp| {
            from_local_module(&psd1, tmp)
        })
    };
    let download = || -> Result<Toolkit> {
        let (url, digest) = release_asset(version)?;
        install(
            cache,
            records,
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
    if !is_folder_name(version) {
        return None;
    }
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

/// The packager's record of a verified toolkit folder: the SHA-256 of each of its files.
#[derive(Serialize, Deserialize)]
struct Record {
    dir: String,
    files: BTreeMap<String, String>,
}

/// The record file for `dir`, named by a hash of its canonical path. A folder that is not
/// there yet is named through its parent, so that it has the same record before it is put
/// in place as after.
fn record_path(records: &Path, dir: &Path) -> PathBuf {
    let canonical = std::fs::canonicalize(dir)
        .ok()
        .or_else(|| {
            let parent = std::fs::canonicalize(dir.parent()?).ok()?;
            Some(parent.join(dir.file_name()?))
        })
        .unwrap_or_else(|| dir.to_path_buf());
    let key = canonical.display().to_string().to_lowercase();
    records.join(format!("{}.json", hex(&Sha256::digest(key.as_bytes()))))
}

fn read_record(records: &Path, dir: &Path) -> Option<BTreeMap<String, String>> {
    let text = std::fs::read_to_string(record_path(records, dir)).ok()?;
    let r: Record = serde_json::from_str(&text).ok()?;
    Some(r.files).filter(|f| !f.is_empty())
}

fn write_record(records: &Path, dir: &Path, files: &BTreeMap<String, String>) -> Result<()> {
    std::fs::create_dir_all(records).map_err(io(records.display()))?;
    let path = record_path(records, dir);
    let record = Record {
        dir: dir.display().to_string(),
        files: files.clone(),
    };
    let text = serde_json::to_string_pretty(&record).expect("serialises");
    std::fs::write(&path, text).map_err(io(path.display()))
}

/// Drops the record of `dir`, so that the folder is not used until it has a record again.
fn forget_record(records: &Path, dir: &Path) -> Result<()> {
    let path = record_path(records, dir);
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io(path.display())(e)),
        _ => Ok(()),
    }
}

/// Moves the verified folder `tmp` into place as `target` and records its files. The old
/// record goes first: stopped anywhere on the way, the cache is left without a record, which
/// has the toolkit fetched and verified again, and never with a record of other files, which
/// would refuse it until the folder was removed by hand.
fn place(
    records: &Path,
    tmp: &Path,
    target: &Path,
    files: &BTreeMap<String, String>,
) -> Result<()> {
    forget_record(records, target)?;
    let _ = std::fs::remove_dir_all(target);
    std::fs::rename(tmp, target).map_err(io(target.display()))?;
    write_record(records, target, files)
}

/// The cached toolkit for `version`, checked against the packager's record of the hashes
/// taken when it was verified. Without a record it is not used: it is fetched and verified
/// again. An error names what changed: the folder has to go before the toolkit is fetched
/// again.
fn checked_cache(cache: &Path, records: &Path, version: &str) -> Result<Option<Toolkit>> {
    let Some(t) = cached(cache, version) else {
        return Ok(None);
    };
    let Some(recorded) = read_record(records, &t.dir) else {
        return Ok(None);
    };
    let now = hash_tree(&t.dir)?;
    let mut changed: Vec<&str> = recorded
        .keys()
        .chain(now.keys())
        .filter(|k| recorded.get(*k) != now.get(*k))
        .map(String::as_str)
        .collect();
    changed.sort_unstable();
    changed.dedup();
    if changed.is_empty() {
        // The folder may change after this check: what the build copies is checked again,
        // file by file, against the record (`Toolkit::read_verified`), not the marker.
        return Ok(Some(Toolkit {
            files: recorded,
            ..t
        }));
    }
    let more = changed.len().saturating_sub(5);
    let mut list = changed
        .iter()
        .take(5)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    if more > 0 {
        list.push_str(&format!(" and {more} more"));
    }
    Err(Error::Verify(format!(
        "the cached PSAppDeployToolkit {version} in {} changed after it was verified ({list}); remove that folder so the toolkit is fetched and verified again",
        t.dir.display()
    )))
}

/// The bytes of the file `rel` of the cached toolkit for `version`, for copying out of the
/// cache: the toolkit is checked as a build checks it, and the bytes returned are checked
/// against the packager's record of that file ([`Toolkit::read_verified`]). `None` when the
/// toolkit is not cached or the packager has no record of it.
pub fn verified_file(cache: &Path, version: &str, rel: &str) -> Result<Option<Vec<u8>>> {
    verified_file_with(cache, &records_dir(), version, rel)
}

fn verified_file_with(
    cache: &Path,
    records: &Path,
    version: &str,
    rel: &str,
) -> Result<Option<Vec<u8>>> {
    checked_cache(cache, records, version)?
        .map(|t| t.read_verified(Path::new(rel)))
        .transpose()
}

/// SHA-256 of every file under `dir` but the marker, by `/`-separated relative path.
fn hash_tree(dir: &Path) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).map_err(io(d.display()))? {
            let entry = entry.map_err(io(d.display()))?;
            let path = entry.path();
            let kind = entry.file_type().map_err(io(path.display()))?;
            if kind.is_dir() {
                stack.push(path);
                continue;
            }
            let rel = file_key(path.strip_prefix(dir).unwrap_or(&path));
            if rel == MARKER {
                continue;
            }
            let bytes = std::fs::read(&path).map_err(io(path.display()))?;
            out.insert(rel, hex(&Sha256::digest(&bytes)));
        }
    }
    Ok(out)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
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

/// Builds the toolkit in a scratch folder of the packager's own, beside the records, and
/// verifies and hashes it there: the cache may be shared, and a file changed there between
/// the signature check and the hashes would be recorded as verified. The verified folder is
/// then copied to a scratch folder next to the cache and moved into place, so a half-written
/// toolkit is never mistaken for a cached one. The record holds the hashes of the packager's
/// copy, so a file changed in the cache on the way is refused when it is read.
fn install(
    cache: &Path,
    records: &Path,
    version: &str,
    now: &str,
    source: &str,
    sha256: Option<String>,
    fill: impl FnOnce(&Path) -> Result<()>,
) -> Result<Toolkit> {
    let target = version_dir(cache, version);
    // A cache on a share is written from several computers: the process id alone is not
    // this packager's own. Two builds can also run in one process.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let machine: String = std::env::var("COMPUTERNAME")
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let scratch = format!(".{version}.{machine}-{}-{n}.tmp", std::process::id());
    let own = records.join(&scratch);
    let tmp = cache.join("psadt").join(&scratch);
    let _ = std::fs::remove_dir_all(&own);
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&own).map_err(io(own.display()))?;
    let result = (|| {
        fill(&own)?;
        let signer = verify_toolkit(&own)?;
        let toolkit = Toolkit {
            version: version.into(),
            dir: target.clone(),
            source: source.into(),
            signer,
            sha256,
            acquired: now.into(),
            files: hash_tree(&own)?,
        };
        copy_dir(&own, &tmp)?;
        let marker = serde_json::to_string_pretty(&toolkit).expect("serialises");
        std::fs::write(tmp.join(MARKER), marker).map_err(io("toolkit marker"))?;
        place(records, &tmp, &target, &toolkit.files)?;
        Ok(toolkit)
    })();
    let _ = std::fs::remove_dir_all(&own);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    result
}

/// Copies the folder `from` to `to`, files and folders.
fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).map_err(io(to.display()))?;
    for entry in std::fs::read_dir(from).map_err(io(from.display()))? {
        let entry = entry.map_err(io(from.display()))?;
        let path = entry.path();
        let dest = to.join(entry.file_name());
        if entry.file_type().map_err(io(path.display()))?.is_dir() {
            copy_dir(&path, &dest)?;
        } else {
            std::fs::copy(&path, &dest).map_err(io(path.display()))?;
        }
    }
    Ok(())
}

/// Who else than [`PSADT_SIGNERS`] may have signed the module file `name`: the publishers of
/// the libraries the toolkit bundles, each for its own files only.
fn bundled_signers(name: &str) -> &'static [&'static str] {
    let name = name.to_ascii_lowercase();
    if name == "newtonsoft.json.dll" {
        &["Json.NET (.NET Foundation)"]
    } else if name.starts_with("system.") && name.ends_with(".dll") {
        &[".NET", "Microsoft Corporation"]
    } else {
        &[]
    }
}

/// `signer`, the name on the file's valid signature, when it is one that file may have. The
/// module loads every validly signed `PSADT*.dll` in its `lib` folder, whoever signed it, so
/// a valid signature alone says too little.
fn expected_signer(path: &Path, signer: Option<String>) -> Result<String> {
    let Some(signer) = signer else {
        return Err(Error::Verify(format!(
            "{} has no signer name",
            path.display()
        )));
    };
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if PSADT_SIGNERS.contains(&signer.as_str()) || bundled_signers(name).contains(&signer.as_str())
    {
        return Ok(signer);
    }
    Err(Error::Verify(format!(
        "{} is signed by {signer}, not by PSAppDeployToolkit's publisher ({})",
        path.display(),
        PSADT_SIGNERS.join(", ")
    )))
}

/// Every script and binary in the module folder and the launcher must be validly signed by
/// one of [`PSADT_SIGNERS`]. Only the libraries the toolkit bundles from others (.NET,
/// Json.NET) keep their own publishers' signatures ([`bundled_signers`]).
/// The toolkit's signer.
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
    let core = [
        dir.join(MODULE).join(format!("{MODULE}.psd1")),
        dir.join(MODULE).join(format!("{MODULE}.psm1")),
        dir.join("Invoke-AppDeployToolkit.exe"),
    ];
    let mut signer = None;
    for f in &core {
        signer = Some(expected_signer(f, signed(f)?)?);
    }
    // Everything in the module folder must be signed, but for the kinds known not to be.
    let module = dir.join(MODULE);
    let mut stack = vec![module];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).map_err(io(d.display()))? {
            let path = entry.map_err(io(d.display()))?.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let kind = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            if kind == "config" {
                config_names_no_code(&path)?;
            } else if !UNSIGNED_MODULE_KINDS.contains(&kind.as_str()) {
                expected_signer(&path, signed(&path)?)?;
            }
        }
    }
    template_matches_module(dir)?;
    Ok(signer)
}

/// What a .NET `.config` file in the module folder may hold: which runtime the program wants
/// and which version of an assembly stands in for another. Elements that name code to load
/// (`codeBase`, `probing`, `appDomainManagerAssembly`, `linkedConfiguration`) are not here.
const CONFIG_ELEMENTS: &[&str] = &[
    "configuration",
    "startup",
    "supportedRuntime",
    "runtime",
    "assemblyBinding",
    "dependentAssembly",
    "assemblyIdentity",
    "bindingRedirect",
];

/// .NET Framework reads `<program>.exe.config` before the program's own code runs and loads
/// the assemblies it names, whatever their extension. The module's own carry no signature, so
/// one that has anything but [`CONFIG_ELEMENTS`] is refused.
fn config_names_no_code(path: &Path) -> Result<()> {
    let bytes = std::fs::read(path).map_err(io(path.display()))?;
    if std::str::from_utf8(&bytes).is_ok_and(only_config_elements) {
        return Ok(());
    }
    Err(Error::Verify(format!(
        "{} may name code to load: it holds more than version redirects",
        path.display()
    )))
}

/// Whether every element of the XML `text` is one of [`CONFIG_ELEMENTS`]. A `<` stands only
/// where markup starts, so what follows each one is all there is to check; comments, CDATA, a
/// DOCTYPE and prefixed names are not on the list. Neither is a declaration of another
/// encoding, in which the same bytes could read as other elements.
fn only_config_elements(text: &str) -> bool {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let body = match text.strip_prefix("<?xml") {
        Some(rest) => match rest.split_once("?>") {
            Some((declaration, body))
                if [r#"version="1.0""#, r#"version="1.0" encoding="utf-8""#]
                    .contains(&declaration.trim().to_ascii_lowercase().as_str()) =>
            {
                body
            }
            _ => return false,
        },
        None => text,
    };
    body.split('<').skip(1).all(|tag| {
        let tag = tag.strip_prefix('/').unwrap_or(tag);
        let end = tag
            .find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
            .unwrap_or(tag.len());
        CONFIG_ELEMENTS.contains(&&tag[..end])
    })
}

/// Kinds of files outside the module folder that nothing runs, loads or takes settings from.
const HARMLESS_KINDS: &[&str] = &["txt", "png", "ico"];

/// The template's own files (the launcher script, Config, Strings, the Extensions module) are
/// unsigned by design, so a download is only as good as the digest GitHub's API reports, and
/// whoever can change the traffic (a TLS-inspecting proxy, for one) can change both. The
/// module carries signed copies of each, already checked: every file outside the module folder
/// must have the same text as one of them, or carry PSADT's own signature. Only
/// [`HARMLESS_KINDS`] need neither; any other kind that carries no signature (a `.config`
/// beside the launcher, for one) is refused, even with a copy in the module, which nothing
/// has checked.
/// The launcher may differ from its module copy only where `New-ADTTemplate` changes it:
/// the module path and `AppScriptDate`.
fn template_matches_module(dir: &Path) -> Result<()> {
    let module = dir.join(MODULE);
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).map_err(io(d.display()))? {
            let path = entry.map_err(io(d.display()))?.path();
            if path == module {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let kind = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            if HARMLESS_KINDS.contains(&kind.as_str()) {
                continue;
            }
            let rel = path.strip_prefix(dir).expect("inside the toolkit");
            let counterparts = [
                module.join(rel),
                module.join("Frontend").join("v4").join(rel),
            ];
            if matches!(kind.as_str(), "dll" | "exe") {
                let bytes = std::fs::read(&path).map_err(io(path.display()))?;
                let same = counterparts
                    .iter()
                    .any(|c| std::fs::read(c).is_ok_and(|b| b == bytes));
                let psadt_signed = || {
                    signed(&path)
                        .ok()
                        .flatten()
                        .is_some_and(|s| PSADT_SIGNERS.contains(&s.as_str()))
                };
                if same || psadt_signed() {
                    continue;
                }
            } else if SIGNED_KINDS.contains(&kind.as_str()) {
                let text = template_text(&path)?;
                let same = counterparts
                    .iter()
                    .filter(|c| c.is_file())
                    .any(|c| signed_copy_text(c).is_ok_and(|t| t == text));
                if same {
                    continue;
                }
            }
            return Err(Error::Verify(format!(
                "{} is not the toolkit's own: it matches no signed file in {MODULE}",
                rel.display()
            )));
        }
    }
    Ok(())
}

/// The whole text of a template's own script for [`template_matches_module`]. Nothing is cut
/// from it but what [`comparable`] evens out: whatever is left out here is shipped unchecked.
fn template_text(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(io(path.display()))?;
    Ok(comparable(&String::from_utf8_lossy(&bytes)))
}

/// The text a template's script must have, from the module's signed copy: without the
/// signature block, and with the launcher's path to the module (`..\..\..\PSAppDeployToolkit`)
/// turned into the template's. That is done to every copy, whatever the file's name: a
/// launcher that kept the old path would look for its module outside the package.
fn signed_copy_text(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(io(path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let text = match text.find("# SIG # Begin signature block") {
        Some(i) => &text[..i],
        None => &text,
    };
    Ok(comparable(text).replace(
        r"$PSScriptRoot\..\..\..\PSAppDeployToolkit",
        r"$PSScriptRoot\PSAppDeployToolkit",
    ))
}

/// `text` without BOM and trailing space, with `\n` line ends and one and the same
/// `AppScriptDate`.
fn comparable(text: &str) -> String {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut out = String::with_capacity(text.len());
    for line in text.trim_end().split('\n') {
        out.push_str(if is_script_date(line) {
            "AppScriptDate = '0000-00-00'"
        } else {
            line
        });
        out.push('\n');
    }
    out
}

/// Whether `line` is `AppScriptDate = 'yyyy-MM-dd'` and nothing more. Anything else after the
/// `=` could be code, and is compared like the rest of the script.
fn is_script_date(line: &str) -> bool {
    line.trim()
        .strip_prefix("AppScriptDate = '")
        .and_then(|rest| rest.strip_suffix('\''))
        .is_some_and(|date| {
            date.len() == 10
                && date.bytes().enumerate().all(|(i, b)| match i {
                    4 | 7 => b == b'-',
                    _ => b.is_ascii_digit(),
                })
        })
}

/// A file's valid Authenticode signature: who signed it.
fn signed(f: &Path) -> Result<Option<String>> {
    let sig = adtwrap_inspect::verify_signature(f)
        .ok_or_else(|| Error::Verify(format!("{} is not signed", f.display())))?;
    if !sig.valid {
        return Err(Error::Verify(format!("{}: {}", f.display(), sig.status)));
    }
    Ok(sig.signer)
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

/// The template asset's URL and SHA256 for a release.
fn release_asset(version: &str) -> Result<(String, Option<String>)> {
    let url = format!("{RELEASES}/tags/{version}");
    let body = adtwrap_net::agent(&url)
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
    let bytes = adtwrap_net::agent(url)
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

/// Most a toolkit may be, unpacked, and the most files it may have: it is a few MB and a few
/// hundred files.
const MAX_UNPACKED: u64 = 1 << 30;
const MAX_ENTRIES: usize = 20_000;

/// Extracts a zip, refusing any entry that would land outside `dest`, and one that unpacks to
/// more than a toolkit ever is.
pub fn unzip(bytes: &[u8], dest: &Path) -> Result<()> {
    unzip_within(bytes, dest, MAX_UNPACKED)
}

fn unzip_within(bytes: &[u8], dest: &Path, max: u64) -> Result<()> {
    use std::io::Read as _;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| Error::Download(format!("not a zip: {e}")))?;
    if archive.len() > MAX_ENTRIES {
        return Err(Error::Verify(format!(
            "the archive has {} files, far more than the toolkit",
            archive.len()
        )));
    }
    let mut left = max;
    for i in 0..archive.len() {
        let entry = archive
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
        // Counted as it is written: the size an entry states is only what it states.
        let n = std::io::copy(&mut entry.take(left + 1), &mut file).map_err(io(out.display()))?;
        left = left.checked_sub(n).ok_or_else(|| {
            Error::Verify(format!(
                "the archive unpacks to more than {} MB, far more than the toolkit",
                max >> 20
            ))
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A toolkit 9.9.9 as a marker describes it, with no files listed.
    fn test_toolkit() -> Toolkit {
        serde_json::from_str(
            r#"{"version":"9.9.9","source":"local module","signer":null,"sha256":null,"acquired":"2026-10-01"}"#,
        )
        .unwrap()
    }

    /// A template as `New-ADTTemplate` and the release zip lay it out: the module with its
    /// signed copies, and the unsigned files next to it.
    fn template_tree() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let w = |rel: &str, text: &str| {
            let p = t.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let sig =
            "\r\n# SIG # Begin signature block\r\n# MIIabc\r\n# SIG # End signature block\r\n";
        let ext = "function Get-X { 'x' }\r\n";
        w(
            "PSAppDeployToolkit/Frontend/v4/Invoke-AppDeployToolkit.ps1",
            &format!(
                "AppScriptDate = '2000-12-31'\r\nImport-Module \"$PSScriptRoot\\..\\..\\..\\PSAppDeployToolkit\\PSAppDeployToolkit.psd1\"\r\n{sig}"
            ),
        );
        w(
            "Invoke-AppDeployToolkit.ps1",
            "\u{feff}AppScriptDate = '2026-01-14'\nImport-Module \"$PSScriptRoot\\PSAppDeployToolkit\\PSAppDeployToolkit.psd1\"\n",
        );
        w(
            "PSAppDeployToolkit/Frontend/v4/PSAppDeployToolkit.Extensions/PSAppDeployToolkit.Extensions.psm1",
            &format!("{ext}{sig}"),
        );
        w(
            "PSAppDeployToolkit.Extensions/PSAppDeployToolkit.Extensions.psm1",
            ext,
        );
        w(
            "PSAppDeployToolkit/Config/config.psd1",
            &format!("@{{ A = 1 }}{sig}"),
        );
        w("Config/config.psd1", "@{ A = 1 }\r\n");
        w(
            "PSAppDeployToolkit/Strings/sv/strings.psd1",
            &format!("@{{ S = 'hej' }}{sig}"),
        );
        w("Strings/sv/strings.psd1", "@{ S = 'hej' }");
        w("Files/Add Setup Files Here.txt", "");
        t
    }

    #[test]
    fn the_templates_own_files_match_their_signed_module_copies() {
        let t = template_tree();
        template_matches_module(t.path()).unwrap();
    }

    /// A download is only as good as the digest GitHub's API reports; whoever can change the
    /// traffic can change both. A changed or added script outside the module is refused.
    #[test]
    fn a_changed_or_added_template_script_is_refused() {
        const IMPORT: &str =
            "Import-Module \"$PSScriptRoot\\PSAppDeployToolkit\\PSAppDeployToolkit.psd1\"\n";
        let dated = |date: &str| format!("AppScriptDate = {date}\n{IMPORT}");
        let (code, joined, no_date) = (
            dated("$(New-Item C:\\pwned)"),
            dated("'2026-01-14'; New-Item C:\\pwned"),
            dated("'$(calc.exe)'"),
        );
        let cases: [(&str, &str); 10] = [
            // Only the module's copy has a signature block; after a marker line in the
            // template's own file anything could follow.
            (
                "PSAppDeployToolkit.Extensions/PSAppDeployToolkit.Extensions.psm1",
                "function Get-X { 'x' }\r\n# SIG # Begin signature block \r\nNew-Item C:\\pwned\r\n",
            ),
            (
                "PSAppDeployToolkit.Extensions/PSAppDeployToolkit.Extensions.psm1",
                "function Get-X { 'x' }\r\n# SIG # Begin signature block\r\n# MIIabc\r\n# SIG # End signature block\r\n",
            ),
            ("Invoke-AppDeployToolkit.ps1", &code),
            ("Invoke-AppDeployToolkit.ps1", &joined),
            ("Invoke-AppDeployToolkit.ps1", &no_date),
            (
                "PSAppDeployToolkit.Extensions/PSAppDeployToolkit.Extensions.psm1",
                "function Get-X { 'x' }\r\nNew-Item C:\\pwned\r\n",
            ),
            ("Config/config.psd1", "@{ A = 2 }"),
            ("Strings/sv/strings.psd1", "@{ S = 'hej'; T = 'x' }"),
            (
                "Invoke-AppDeployToolkit.ps1",
                "AppScriptDate = '2026-01-14'\nImport-Module \"$PSScriptRoot\\PSAppDeployToolkit\\PSAppDeployToolkit.psd1\"\nNew-Item C:\\pwned\n",
            ),
            ("SupportFiles/Run-Me.ps1", "New-Item C:\\pwned"),
        ];
        for (rel, text) in cases {
            let t = template_tree();
            let p = t.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
            let err = template_matches_module(t.path()).unwrap_err().to_string();
            assert!(err.contains("is not the toolkit's own"), "{rel}: {err}");
        }

        // The module copy's own path to the module leads out of the package, also under a
        // name that only Windows takes for the launcher's.
        for name in ["Invoke-AppDeployToolkit.ps1", "invoke-appdeploytoolkit.ps1"] {
            let t = template_tree();
            std::fs::remove_file(t.path().join("Invoke-AppDeployToolkit.ps1")).unwrap();
            std::fs::write(
                t.path().join(name),
                "AppScriptDate = '2026-01-14'\nImport-Module \"$PSScriptRoot\\..\\..\\..\\PSAppDeployToolkit\\PSAppDeployToolkit.psd1\"\n",
            )
            .unwrap();
            let err = template_matches_module(t.path()).unwrap_err().to_string();
            assert!(err.contains("is not the toolkit's own"), "{name}: {err}");
        }
    }

    /// .NET Framework reads a `.config` beside the launcher before the launcher's own code and
    /// loads the assembly it names, whatever its extension. Only kinds known to be harmless go
    /// unchecked, and a copy in the module of a kind that is not checked there proves nothing.
    #[test]
    fn a_file_of_an_unchecked_kind_outside_the_module_is_refused() {
        for rel in [
            "Invoke-AppDeployToolkit.exe.config",
            "Invoke-AppDeployToolkit.exe.CONFIG",
            "SupportFiles/x.dat",
            "SupportFiles/x.cmd",
            "Files/no-extension",
        ] {
            for copy_in_module in [false, true] {
                let t = template_tree();
                let mut places = vec![t.path().join(rel)];
                if copy_in_module {
                    places.push(t.path().join(MODULE).join("Frontend/v4").join(rel));
                }
                for p in places {
                    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                    std::fs::write(&p, "x").unwrap();
                }
                let err = template_matches_module(t.path()).unwrap_err().to_string();
                assert!(err.contains("is not the toolkit's own"), "{rel}: {err}");
            }
        }

        let t = template_tree();
        for rel in [
            "Assets/AppIcon.png",
            "Assets/AppIcon.ico",
            "SupportFiles/Add Supporting Files Here.txt",
        ] {
            let p = t.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "x").unwrap();
        }
        template_matches_module(t.path()).unwrap();
    }

    /// As PSADT 4.1.8 ships it beside the programs in the module's `lib` folder.
    const MODULE_CONFIG: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<configuration>
  <runtime>
    <assemblyBinding xmlns="urn:schemas-microsoft-com:asm.v1">
      <dependentAssembly>
        <assemblyIdentity name="System.Numerics.Vectors" publicKeyToken="b03f5f7f11d50a3a" culture="neutral" />
        <bindingRedirect oldVersion="0.0.0.0-4.1.6.0" newVersion="4.1.6.0" />
      </dependentAssembly>
    </assemblyBinding>
  </runtime>
</configuration>
"#;

    #[test]
    fn a_module_config_that_may_name_code_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("PSADT.ClientServer.Client.exe.config");
        let check = |bytes: &[u8]| {
            std::fs::write(&path, bytes).unwrap();
            config_names_no_code(&path)
        };
        let utf16 =
            |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };

        check(MODULE_CONFIG.as_bytes()).unwrap();
        check(MODULE_CONFIG.replace('\n', "\r\n").as_bytes()).unwrap();
        check(format!("\u{feff}{MODULE_CONFIG}").as_bytes()).unwrap();
        check(br#"<configuration><startup><supportedRuntime version="v4.0"/></startup></configuration>"#)
            .unwrap();

        for added in [
            r#"<appDomainManagerAssembly value="x, Version=1.0.0.0" />"#,
            r#"<appDomainManagerType value="X" />"#,
            r#"<assemblyBinding xmlns="urn:schemas-microsoft-com:asm.v1"><probing privatePath="x"/></assemblyBinding>"#,
            r#"<codeBase version="1.0.0.0" href="x.dat"/>"#,
            "<codeBase\nversion=\"1.0.0.0\" href=\"x.dat\"/>",
            r#"<a:codeBase xmlns:a="urn:schemas-microsoft-com:asm.v1" href="x.dat"/>"#,
            r#"<linkedConfiguration href="x.txt"/>"#,
            "<!-- x -->",
            "<![CDATA[x]]>",
        ] {
            let text = MODULE_CONFIG.replace("<runtime>", &format!("<runtime>{added}"));
            assert!(
                matches!(check(text.as_bytes()), Err(Error::Verify(_))),
                "{added}"
            );
        }

        // The same bytes in another encoding, or entities, could be other elements.
        for text in [
            MODULE_CONFIG.replace("utf-8", "utf-7"),
            MODULE_CONFIG.replace("?>", "?><!DOCTYPE configuration [<!ENTITY x 'y'>]>"),
        ] {
            assert!(check(text.as_bytes()).is_err(), "{text}");
        }
        assert!(check(&utf16(MODULE_CONFIG)).is_err());
        assert!(check(&utf16(&format!("\u{feff}{MODULE_CONFIG}"))).is_err());
    }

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

    #[test]
    fn an_archive_that_unpacks_to_too_much_is_refused() {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut w = zip::ZipWriter::new(&mut buf);
        for name in ["a", "b"] {
            w.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut w, &[0; 1000]).unwrap();
        }
        w.finish().unwrap();
        let dir = tempfile::tempdir().unwrap();
        assert!(unzip_within(buf.get_ref(), dir.path(), 2000).is_ok());
        let err = unzip_within(buf.get_ref(), dir.path(), 1999)
            .unwrap_err()
            .to_string();
        assert!(err.contains("far more than the toolkit"), "{err}");
    }

    #[test]
    fn a_module_file_signed_by_someone_else_is_refused() {
        const PSADT: &str = "Patch My PC, LLC";
        const JSON: &str = "Json.NET (.NET Foundation)";
        let check = |name: &str, signer: &str| {
            expected_signer(&Path::new("lib").join(name), Some(signer.to_string())).is_ok()
        };
        for (name, signer) in [
            ("PSADT.dll", PSADT),
            ("PSAppDeployToolkit.psm1", PSADT),
            ("System.Memory.dll", ".NET"),
            ("System.Memory.dll", "Microsoft Corporation"),
            ("Newtonsoft.Json.dll", JSON),
        ] {
            assert!(check(name, signer), "{name}: {signer}");
        }
        for (name, signer) in [
            ("PSADT.dll", "Contoso"),
            ("PSADT.X.dll", ".NET"),
            ("PSADT.X.dll", "Microsoft Corporation"),
            ("PSAppDeployToolkit.psm1", "Microsoft Corporation"),
            ("System.Memory.dll", "Contoso"),
            ("System.Memory.dll", JSON),
            ("System.ps1", ".NET"),
            ("Newtonsoft.Json.dll", ".NET"),
        ] {
            assert!(!check(name, signer), "{name}: {signer}");
        }
        assert!(expected_signer(Path::new("PSADT.dll"), None).is_err());
    }

    /// Builds the 4.1.8 toolkit from the locally installed module, when there is one.
    #[test]
    fn local_module_round_trip() {
        if find_local_module("4.1.8").is_none() {
            eprintln!("PSAppDeployToolkit 4.1.8 is not installed; skipped");
            return;
        }
        let cache = tempfile::tempdir().unwrap();
        let records = tempfile::tempdir().unwrap();
        let acquire = |cache: &Path| {
            acquire_with(
                "4.1.8",
                Source::LocalModule,
                cache,
                records.path(),
                "2026-10-17",
            )
        };
        let t = acquire(cache.path()).unwrap();
        assert_eq!(t.source, "local module");
        assert!(t.dir.join("Invoke-AppDeployToolkit.ps1").is_file());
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
        assert!(t.files.len() > 100, "{}", t.files.len());

        // Unchanged: the cache is used. Changed: the build stops and names the file.
        assert!(
            checked_cache(cache.path(), records.path(), "4.1.8")
                .unwrap()
                .is_some()
        );
        let config = t.dir.join("Config").join("config.psd1");
        let mut text = std::fs::read_to_string(&config).unwrap();
        text.push_str("\n# changed\n");
        std::fs::write(&config, &text).unwrap();
        let e = acquire(cache.path()).unwrap_err();
        assert!(e.to_string().contains("Config/config.psd1"), "{e}");

        // Hashes rewritten beside the change, in the cache's own marker, change nothing:
        // the record is the packager's.
        let mut marker: Toolkit =
            serde_json::from_str(&std::fs::read_to_string(t.dir.join(MARKER)).unwrap()).unwrap();
        marker.files = hash_tree(&t.dir).unwrap();
        std::fs::write(t.dir.join(MARKER), serde_json::to_string(&marker).unwrap()).unwrap();
        assert!(acquire(cache.path()).is_err());

        // So is a library with someone else's valid signature, under a name the module loads.
        let lib = t.dir.join(MODULE).join("lib");
        let dotnet = std::fs::read_dir(&lib)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| {
                p.extension().is_some_and(|e| e == "dll")
                    && signed(p).is_ok_and(|s| s.as_deref() == Some(".NET"))
            })
            .expect("a library signed by .NET");
        for name in ["PSADT.X.dll", "PSADT.X.dllx", "PSADT.X.d ll", "PSADT"] {
            let copy = lib.join(name);
            std::fs::copy(&dotnet, &copy).unwrap();
            let e = verify_toolkit(&t.dir).unwrap_err().to_string();
            assert!(e.contains(name) && e.contains("is signed by .NET"), "{e}");
            std::fs::remove_file(&copy).unwrap();
        }

        // A module `.config` that names an assembly is refused, with every signature valid.
        std::fs::write(
            t.dir.join(MODULE).join("lib").join("x.exe.config"),
            r#"<configuration><runtime><appDomainManagerAssembly value="x" /></runtime></configuration>"#,
        )
        .unwrap();
        let e = verify_toolkit(&t.dir).unwrap_err().to_string();
        assert!(e.contains("may name code to load"), "{e}");
    }

    #[test]
    fn a_cache_without_the_packagers_record_is_not_trusted() {
        let cache = tempfile::tempdir().unwrap();
        let records = tempfile::tempdir().unwrap();
        let dir = version_dir(cache.path(), "9.9.9");
        std::fs::create_dir_all(dir.join(MODULE)).unwrap();
        std::fs::write(dir.join("Invoke-AppDeployToolkit.ps1"), "x").unwrap();
        std::fs::write(dir.join(MODULE).join(format!("{MODULE}.psd1")), "@{}").unwrap();
        let mut t: Toolkit = test_toolkit();
        // A marker that lists the files as they are, as anyone who changed them could write.
        t.files = hash_tree(&dir).unwrap();
        std::fs::write(dir.join(MARKER), serde_json::to_string(&t).unwrap()).unwrap();
        assert!(cached(cache.path(), "9.9.9").is_some());
        assert!(
            checked_cache(cache.path(), records.path(), "9.9.9")
                .unwrap()
                .is_none()
        );

        // With the packager's record of those files, it is used; changed after, it stops.
        write_record(records.path(), &dir, &t.files).unwrap();
        assert!(
            checked_cache(cache.path(), records.path(), "9.9.9")
                .unwrap()
                .is_some()
        );
        // What it hands over to check files against is the record, whatever the marker says.
        let mut lying = t.clone();
        lying
            .files
            .insert("Invoke-AppDeployToolkit.ps1".into(), "0".repeat(64));
        std::fs::write(dir.join(MARKER), serde_json::to_string(&lying).unwrap()).unwrap();
        let checked = checked_cache(cache.path(), records.path(), "9.9.9")
            .unwrap()
            .unwrap();
        assert_eq!(checked.files, t.files);
        std::fs::write(dir.join("Invoke-AppDeployToolkit.ps1"), "changed").unwrap();
        assert!(matches!(
            checked_cache(cache.path(), records.path(), "9.9.9"),
            Err(Error::Verify(_))
        ));
    }

    #[test]
    fn a_file_is_copied_out_of_the_cache_only_as_recorded() {
        let cache = tempfile::tempdir().unwrap();
        let records = tempfile::tempdir().unwrap();
        let dir = version_dir(cache.path(), "9.9.9");
        std::fs::create_dir_all(dir.join(MODULE)).unwrap();
        std::fs::write(dir.join("Invoke-AppDeployToolkit.ps1"), "x").unwrap();
        std::fs::write(dir.join(MODULE).join(format!("{MODULE}.psd1")), "@{}").unwrap();
        let t: Toolkit = test_toolkit();
        std::fs::write(dir.join(MARKER), serde_json::to_string(&t).unwrap()).unwrap();
        let file = |rel| verified_file_with(cache.path(), records.path(), "9.9.9", rel);

        // Without the packager's record nothing is handed out.
        assert!(file("Invoke-AppDeployToolkit.ps1").unwrap().is_none());

        // With it, the recorded bytes are; a path the record does not list is refused.
        write_record(records.path(), &dir, &hash_tree(&dir).unwrap()).unwrap();
        assert_eq!(
            file("Invoke-AppDeployToolkit.ps1").unwrap().as_deref(),
            Some(&b"x"[..])
        );
        assert!(matches!(
            file("../Invoke-AppDeployToolkit.ps1"),
            Err(Error::Verify(_))
        ));

        // Changed after it was recorded: refused.
        std::fs::write(dir.join("Invoke-AppDeployToolkit.ps1"), "changed").unwrap();
        assert!(matches!(
            file("Invoke-AppDeployToolkit.ps1"),
            Err(Error::Verify(_))
        ));
    }

    /// A file changed after the check is refused when read; what is returned is what was
    /// checked.
    #[test]
    fn only_verified_bytes_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let rel = Path::new(MODULE).join(format!("{MODULE}.psm1"));
        std::fs::create_dir_all(dir.path().join(MODULE)).unwrap();
        std::fs::write(dir.path().join(&rel), "verified").unwrap();
        let mut t: Toolkit = test_toolkit();
        t.dir = dir.path().to_path_buf();
        t.files = hash_tree(dir.path()).unwrap();
        assert_eq!(t.read_verified(&rel).unwrap(), b"verified");
        std::fs::write(dir.path().join(&rel), "swapped").unwrap();
        assert!(matches!(t.read_verified(&rel), Err(Error::Verify(_))));
        std::fs::write(dir.path().join("added.ps1"), "x").unwrap();
        assert!(matches!(
            t.read_verified(Path::new("added.ps1")),
            Err(Error::Verify(_))
        ));
    }

    /// A toolkit folder with a marker that matches its files, as `install` leaves in `tmp`.
    fn toolkit_folder(dir: &Path, script: &str) -> BTreeMap<String, String> {
        std::fs::create_dir_all(dir.join(MODULE)).unwrap();
        std::fs::write(dir.join("Invoke-AppDeployToolkit.ps1"), script).unwrap();
        std::fs::write(dir.join(MODULE).join(format!("{MODULE}.psd1")), "@{}").unwrap();
        let mut t = test_toolkit();
        t.files = hash_tree(dir).unwrap();
        std::fs::write(dir.join(MARKER), serde_json::to_string(&t).unwrap()).unwrap();
        t.files
    }

    /// The script of a toolkit made from the local module carries the day it was made, so a
    /// new folder never matches the record of the one before it.
    #[test]
    fn a_toolkit_stopped_on_its_way_into_the_cache_is_fetched_again() {
        let cache = tempfile::tempdir().unwrap();
        let records = tempfile::tempdir().unwrap();
        let target = version_dir(cache.path(), "9.9.9");
        let tmp = cache.path().join("psadt").join(".9.9.9.tmp");
        let checked = || checked_cache(cache.path(), records.path(), "9.9.9");

        // The record is the same file whether the folder is there yet or not.
        std::fs::create_dir_all(cache.path().join("psadt")).unwrap();
        let before = record_path(records.path(), &target);
        let first = toolkit_folder(&tmp, "made on the first day");
        place(records.path(), &tmp, &target, &first).unwrap();
        assert_eq!(record_path(records.path(), &target), before);
        assert_eq!(checked().unwrap().unwrap().files, first);

        // The folder is removed by hand and the next one gets as far as into place, with no
        // record written: it is not used, and not refused either.
        std::fs::remove_dir_all(&target).unwrap();
        toolkit_folder(&tmp, "made on the second day");
        forget_record(records.path(), &target).unwrap();
        std::fs::rename(&tmp, &target).unwrap();
        assert!(checked().unwrap().is_none());

        // The one after that replaces it and is used.
        let third = toolkit_folder(&tmp, "made on the third day");
        place(records.path(), &tmp, &target, &third).unwrap();
        assert_eq!(checked().unwrap().unwrap().files, third);
    }

    /// The version may come from a company's shared settings: a path in it would lead to a
    /// toolkit or a module outside the folders adtwrap looks in.
    #[test]
    fn a_path_is_not_a_version() {
        for path in [
            "",
            " ",
            ".",
            "..",
            ". .",
            "...",
            "../x",
            r"..\x",
            "/x",
            r"\x",
            "4.1.8/x",
            r"\\192.0.2.1\share\x",
            "//192.0.2.1/share/x",
            r"\\?\C:\x",
            r"C:\x",
            "C:x",
            "4.1.8\0",
        ] {
            assert!(!is_folder_name(path), "{path:?}");
        }

        let cache = tempfile::tempdir().unwrap();
        let records = tempfile::tempdir().unwrap();
        let add = |version: &str| {
            let dir = version_dir(cache.path(), version);
            let files = toolkit_folder(&dir, "x");
            write_record(records.path(), &dir, &files).unwrap();
        };
        let get = |version: &str| {
            acquire_with(
                version,
                Source::LocalModule,
                cache.path(),
                records.path(),
                "2026-10-17",
            )
        };

        // Any one folder name is a version, not only digits and dots.
        for name in ["4.1.8", "4.1.8_custom", "4.1.8+1", "4.1.8 - Copy"] {
            add(name);
            assert!(cached(cache.path(), name).is_some(), "{name}");
            assert!(get(name).is_ok(), "{name}");
        }

        // A complete toolkit beside the cached ones, with a record, is not reached by a path.
        add("../outside");
        assert!(cached(cache.path(), "../outside").is_none());
        assert!(matches!(get("../outside"), Err(Error::Version(_))));
    }

    /// A new toolkit is filled, verified and hashed in the packager's own folder, never in
    /// the cache someone else may write to; the scratch folder goes when it is done.
    #[test]
    fn a_new_toolkit_is_verified_outside_the_cache() {
        let cache = tempfile::tempdir().unwrap();
        let records = tempfile::tempdir().unwrap();
        let mut filled = None;
        let e = install(
            cache.path(),
            records.path(),
            "9.9.9",
            "2026-10-25",
            "local module",
            None,
            |dir| {
                filled = Some(dir.to_path_buf());
                Err(Error::Template("stopped".into()))
            },
        )
        .unwrap_err();
        assert!(matches!(e, Error::Template(_)), "{e}");
        let filled = filled.unwrap();
        assert!(filled.starts_with(records.path()), "{}", filled.display());
        assert!(!filled.starts_with(cache.path()), "{}", filled.display());
        assert!(!filled.exists());
    }

    /// Network test: `ADTWRAP_TEST_DOWNLOAD=1 cargo test -p adtwrap-psadt download`.
    #[test]
    fn download_round_trip() {
        if std::env::var_os("ADTWRAP_TEST_DOWNLOAD").is_none() {
            return;
        }
        let cache = tempfile::tempdir().unwrap();
        let records = tempfile::tempdir().unwrap();
        let t = acquire_with(
            "4.1.8",
            Source::Download,
            cache.path(),
            records.path(),
            "2026-10-17",
        )
        .unwrap();
        assert_eq!(t.source, "GitHub release");
        assert_eq!(
            t.sha256.as_deref(),
            Some("50cb8d32973fc7648060a48cad63912ecb5caca5a70754f37e83aa06bd380283")
        );
        assert!(t.signer.is_some());
    }
}
