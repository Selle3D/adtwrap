//! Packages from WinGet: search the `winget` source, download an installer with `winget
//! download` and read the manifest it leaves beside the installer.
//!
//! `winget download` checks the installer's SHA-256 against the manifest before it keeps
//! it; adtwrap never passes `--ignore-security-hash`, so a download that fails the check is
//! an error. Ids, versions and queries reach `winget` as separate arguments, never through
//! a shell. The manifest is read only for the few flat fields a package needs, so no YAML
//! library is added for it.

use std::path::{Path, PathBuf};
use std::process::Command;

use adtwrap_types::{Arch, DetectionRule, ParamValue};
use serde::Serialize;

use crate::{Env, Error, NewPackage, NewRequest, Result};

/// A package `winget search` found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hit {
    pub name: String,
    pub id: String,
    pub version: String,
}

/// What a package needs from a WinGet manifest, for the installer that was downloaded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Manifest {
    pub id: String,
    pub version: String,
    pub name: String,
    pub publisher: String,
    pub description: Option<String>,
    pub license: Option<String>,
    pub homepage: Option<String>,
    pub installer_url: Option<String>,
    pub installer_sha256: Option<String>,
    pub installer_type: Option<String>,
    pub architecture: Option<String>,
    pub scope: Option<String>,
    /// For an EXE, the name of its key under Uninstall; for an MSI, its ProductCode.
    pub product_code: Option<String>,
    /// The name Add/Remove Programs shows, when the manifest gives one.
    pub display_name: Option<String>,
    pub silent: Option<String>,
    pub silent_with_progress: Option<String>,
    /// Switches the package always needs, on top of the silent ones.
    pub custom: Option<String>,
}

/// An installer `winget download` kept, with its manifest.
#[derive(Debug, Clone, Serialize)]
pub struct Download {
    pub installer: PathBuf,
    pub manifest: Manifest,
}

/// `winget.exe` as App Installer puts it in the user's own `WindowsApps` folder (`local` is
/// `%LOCALAPPDATA%`), when it is there. It is never looked up by name: that would run a
/// `winget.exe` beside adtwrap, or one earlier on the PATH, before the real one.
fn winget_in(local: &Path) -> Option<PathBuf> {
    let exe = local.join(r"Microsoft\WindowsApps\winget.exe");
    // An app execution alias: a link only Windows can follow, so it is not followed here.
    (local.is_absolute() && exe.symlink_metadata().is_ok()).then_some(exe)
}

fn winget() -> Result<Command> {
    let exe = std::env::var_os("LOCALAPPDATA")
        .and_then(|local| winget_in(Path::new(&local)))
        .ok_or_else(|| {
            Error::Other(
                "winget is not installed for this Windows account; install App Installer from the Microsoft Store".into(),
            )
        })?;
    let mut cmd = Command::new(exe);
    adtwrap_process::hidden(&mut cmd);
    Ok(cmd)
}

/// What winget ends with when nothing matches a search
/// (`APPINSTALLER_CLI_ERROR_NO_APPLICATIONS_FOUND`, 0x8A150014).
const NOTHING_FOUND: i32 = 0x8A15_0014_u32.cast_signed();

/// Runs winget with `args` and the flags that keep it from asking anything; its output,
/// or what it said when it failed.
fn run(args: &[&str]) -> Result<String> {
    run_or(args, None).map(Option::unwrap_or_default)
}

/// [`run`], with `None` when winget ends with the code `nothing`.
fn run_or(args: &[&str], nothing: Option<i32>) -> Result<Option<String>> {
    let out = winget()?
        .args(args)
        .args(["--accept-source-agreements", "--disable-interactivity"])
        .output()
        .map_err(|e| {
            Error::Other(format!(
                "could not start winget ({e}); install App Installer from the Microsoft Store"
            ))
        })?;
    let text = lines(&String::from_utf8_lossy(&out.stdout));
    if out.status.success() {
        Ok(Some(text))
    } else if nothing.is_some() && out.status.code() == nothing {
        Ok(None)
    } else {
        let errors = lines(&String::from_utf8_lossy(&out.stderr));
        let said = [&text, &errors]
            .into_iter()
            .find_map(|t| t.lines().rev().map(str::trim).find(|l| l.len() > 3))
            .unwrap_or("it gave no message");
        // The code is what a search finds winget's explanation by.
        let code = out
            .status
            .code()
            .map(|c| format!(" (0x{c:08X})"))
            .unwrap_or_default();
        Err(Error::Other(format!("winget failed: {said}{code}")))
    }
}

/// The text as a console shows it: each line as it stood after its last carriage return,
/// so winget's progress spinners and bars drop out.
fn lines(text: &str) -> String {
    text.lines()
        .map(|l| l.rsplit('\r').next().unwrap_or(l))
        .filter(|l| !l.trim().is_empty() && !l.contains(['█', '▒']))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A WinGet package id: letters, digits and `.-_+`, as the repository allows.
pub fn check_id(id: &str) -> Result<&str> {
    let id = id.trim();
    let ok = !id.is_empty()
        && id.len() <= 128
        && id.contains('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'));
    if ok {
        Ok(id)
    } else {
        Err(Error::Other(format!(
            "{id} is not a WinGet package id, such as 7zip.7zip"
        )))
    }
}

/// The installer types WinGet manifests name.
pub const INSTALLER_TYPES: &[&str] = &[
    "msi", "wix", "msix", "appx", "exe", "inno", "nullsoft", "burn", "portable", "zip",
];

fn check_installer_type(t: &str) -> Result<&str> {
    INSTALLER_TYPES
        .iter()
        .find(|k| k.eq_ignore_ascii_case(t))
        .copied()
        .ok_or_else(|| {
            Error::Other(format!(
                "{t} is not an installer type WinGet knows ({})",
                INSTALLER_TYPES.join(", ")
            ))
        })
}

fn check_version(v: &str) -> Result<&str> {
    let v = v.trim();
    let ok = !v.is_empty()
        && v.len() <= 64
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'));
    if ok {
        Ok(v)
    } else {
        Err(Error::Other(format!("{v} is not a version WinGet knows")))
    }
}

/// Packages in the `winget` source matching `query`, as `winget search` lists them.
pub fn search(query: &str) -> Result<Vec<Hit>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    // winget answers a search without results with a failure of its own.
    let found = run_or(
        &["search", "--source", "winget", "--query", query],
        Some(NOTHING_FOUND),
    )?;
    Ok(found.map(|text| parse_search(&text)).unwrap_or_default())
}

/// The table `winget search` prints: the line before the dashes names the columns, which
/// start where its words start; Name, Id and Version are the first three.
fn parse_search(text: &str) -> Vec<Hit> {
    let lines: Vec<&str> = text.lines().collect();
    let Some(dashes) = lines
        .iter()
        .position(|l| l.trim().len() > 10 && l.trim().chars().all(|c| c == '-'))
    else {
        return Vec::new();
    };
    let Some(header) = dashes.checked_sub(1).map(|i| lines[i]) else {
        return Vec::new();
    };
    let header: Vec<char> = header.chars().collect();
    let starts: Vec<usize> = (0..header.len())
        .filter(|&i| header[i] != ' ' && (i == 0 || header[i - 1] == ' '))
        .collect();
    if starts.len() < 3 {
        return Vec::new();
    }
    let cell = |row: &[char], n: usize| -> String {
        let from = starts[n].min(row.len());
        let to = starts
            .get(n + 1)
            .copied()
            .unwrap_or(row.len())
            .min(row.len());
        row[from..to].iter().collect::<String>().trim().to_string()
    };
    lines[dashes + 1..]
        .iter()
        .filter_map(|l| {
            let row: Vec<char> = l.chars().collect();
            let hit = Hit {
                name: cell(&row, 0),
                id: cell(&row, 1),
                version: cell(&row, 2),
            };
            check_id(&hit.id).is_ok().then_some(hit)
        })
        .collect()
}

/// The versions of `id` in the `winget` source, newest first.
pub fn versions(id: &str) -> Result<Vec<String>> {
    let id = check_id(id)?;
    let text = run(&[
        "show",
        "--id",
        id,
        "--exact",
        "--versions",
        "--source",
        "winget",
    ])?;
    let lines: Vec<&str> = text.lines().collect();
    let Some(dashes) = lines
        .iter()
        .position(|l| l.trim().len() > 2 && l.trim().chars().all(|c| c == '-'))
    else {
        return Ok(Vec::new());
    };
    Ok(lines[dashes + 1..]
        .iter()
        .map(|l| l.trim().to_string())
        .filter(|v| check_version(v).is_ok())
        .collect())
}

fn arch_name(a: Arch) -> &'static str {
    match a {
        Arch::X86 => "x86",
        Arch::X64 => "x64",
        Arch::Arm64 => "arm64",
    }
}

/// The installer types asked for in turn when the packager names none: an MSI first
/// (WinGet calls a WiX-built one `wix`), and only then whatever winget picks, which may be
/// an EXE.
const PREFERRED_TYPES: [Option<&str>; 3] = [Some("msi"), Some("wix"), None];

/// Downloads `id` (its `version`, else the newest) for `arch` into `dir`, which must be
/// empty, and reads the manifest that came with it. Without an `installer_type`, an MSI is
/// always taken over an EXE when the package has one; within each type a machine-wide
/// installer is asked for first.
pub fn download(
    id: &str,
    version: Option<&str>,
    arch: Option<Arch>,
    installer_type: Option<&str>,
    dir: &Path,
) -> Result<Download> {
    let id = check_id(id)?;
    let version = version.map(check_version).transpose()?;
    let installer_type = installer_type
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(check_installer_type)
        .transpose()?;
    let dir_text = dir.display().to_string();
    let mut args = vec![
        "download",
        "--id",
        id,
        "--exact",
        "--source",
        "winget",
        "--download-directory",
        dir_text.as_str(),
        "--accept-package-agreements",
        "--skip-dependencies",
    ];
    if let Some(v) = version {
        args.extend(["--version", v]);
    }
    if let Some(a) = arch {
        args.extend(["--architecture", arch_name(a)]);
    }
    let types: Vec<Option<&str>> = match installer_type {
        Some(t) => vec![Some(t)],
        None => PREFERRED_TYPES.to_vec(),
    };
    let mut last = None;
    'tries: for t in types {
        let mut with_type = args.clone();
        if let Some(t) = t {
            with_type.extend(["--installer-type", t]);
        }
        let machine = [with_type.as_slice(), &["--scope", "machine"]].concat();
        for attempt in [machine, with_type] {
            match run(&attempt) {
                Ok(_) => {
                    last = None;
                    break 'tries;
                }
                Err(err) => last = Some(err),
            }
        }
    }
    if let Some(err) = last {
        return Err(err);
    }
    let files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(crate::io(dir))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    let yaml = files
        .iter()
        .find(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("yaml"))
        })
        .ok_or_else(|| Error::Other("winget left no manifest beside the installer".into()))?;
    let installer = files
        .iter()
        .find(|p| {
            p.extension()
                .is_some_and(|x| !x.eq_ignore_ascii_case("yaml"))
        })
        .ok_or_else(|| Error::Other("winget left no installer".into()))?;
    let text = std::fs::read_to_string(yaml).map_err(crate::io(yaml))?;
    let manifest = parse_manifest(&text);
    if manifest.publisher.is_empty() || manifest.name.is_empty() || manifest.version.is_empty() {
        return Err(Error::Other(format!(
            "the manifest of {id} does not name its publisher, name and version"
        )));
    }
    // winget names the file after the package; the publisher's own name is the one people
    // know and the one logs and Add/Remove Programs mention.
    let installer = match original_name(&manifest, installer) {
        Some(name) => {
            let to = dir.join(name);
            std::fs::rename(installer, &to).map_err(crate::io(&to))?;
            to
        }
        None => installer.clone(),
    };
    Ok(Download {
        installer,
        manifest,
    })
}

/// The file name in the installer's URL, when it is a plain name with the extension of
/// the file winget kept.
fn original_name(m: &Manifest, kept: &Path) -> Option<String> {
    let url = m.installer_url.as_deref()?;
    let path = url.split(['?', '#']).next()?;
    let name = path.rsplit('/').next()?.trim();
    let ext = kept.extension()?.to_string_lossy().to_lowercase();
    let same_ext = Path::new(name)
        .extension()
        .is_some_and(|x| x.to_string_lossy().to_lowercase() == ext);
    (same_ext && adtwrap_types::relpath::plain_name_problem(name).is_none() && !name.contains('%'))
        .then(|| name.to_string())
}

/// A YAML scalar as written in a WinGet manifest: plain, 'single' or "double" quoted.
fn scalar(v: &str) -> String {
    let v = v.trim();
    if let Some(inner) = v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return inner.replace("''", "'");
    }
    if let Some(inner) = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return inner.replace("\\\"", "\"").replace("\\\\", "\\");
    }
    v.to_string()
}

/// Reads the fields a package needs from a merged WinGet manifest: the top-level ones, and
/// those of the first installer and its switches. Nested lists and the other locales are
/// passed over.
pub fn parse_manifest(text: &str) -> Manifest {
    let mut m = Manifest::default();
    let mut section = "";
    // Which item of Installers the line is in (1 is the first); 0 before the first.
    let mut installer = 0;
    let mut in_switches = false;
    let mut in_arp = false;
    for raw in text.lines() {
        let indent = raw.len() - raw.trim_start().len();
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // A list item counts as two deeper than its dash, where its keys line up.
        let (depth, body, item) = match line.strip_prefix("- ") {
            Some(rest) => (indent + 2, rest.trim(), true),
            None => (indent, line, false),
        };
        let Some((key, value)) = body.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let v = || Some(scalar(value)).filter(|s| !s.is_empty());
        if depth == 0 {
            in_switches = false;
            in_arp = false;
            section = if value.trim().is_empty() { key } else { "" };
            match key {
                "PackageIdentifier" => m.id = scalar(value),
                "PackageVersion" => m.version = scalar(value),
                "PackageName" => m.name = scalar(value),
                "Publisher" => m.publisher = scalar(value),
                "ShortDescription" => m.description = v(),
                "License" => m.license = v(),
                "PackageUrl" => m.homepage = v(),
                "PublisherUrl" if m.homepage.is_none() => m.homepage = v(),
                "InstallerType" => m.installer_type = v(),
                "Scope" => m.scope = v(),
                _ => {}
            }
            continue;
        }
        if section != "Installers" {
            continue;
        }
        if item && indent == 0 {
            installer += 1;
        }
        if installer != 1 {
            continue;
        }
        if depth == 2 {
            in_switches = key == "InstallerSwitches";
            in_arp = key == "AppsAndFeaturesEntries";
            match key {
                "Architecture" => m.architecture = v(),
                "InstallerType" => m.installer_type = v(),
                "InstallerUrl" => m.installer_url = v(),
                "InstallerSha256" => m.installer_sha256 = v(),
                "Scope" => m.scope = v(),
                "ProductCode" => m.product_code = v(),
                _ => {}
            }
        } else if in_switches && depth == 4 {
            match key {
                "Silent" => m.silent = v(),
                "SilentWithProgress" => m.silent_with_progress = v(),
                "Custom" => m.custom = v(),
                _ => {}
            }
        } else if in_arp && depth == 4 {
            match key {
                "DisplayName" if m.display_name.is_none() => m.display_name = v(),
                "ProductCode" if m.product_code.is_none() => m.product_code = v(),
                _ => {}
            }
        }
    }
    m
}

/// A folder of its own under `%LOCALAPPDATA%\adtwrap\WinGet` for one download.
pub fn download_dir() -> Result<PathBuf> {
    own_dir("WinGet", "download-")
}

/// A new folder under `%LOCALAPPDATA%\adtwrap\<kind>`, which only this user can write;
/// folders there older than a day are removed first.
pub(crate) fn own_dir(kind: &str, prefix: &str) -> Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("adtwrap")
        .join(kind);
    std::fs::create_dir_all(&base).map_err(crate::io(&base))?;
    if let Ok(entries) = std::fs::read_dir(&base) {
        let day = std::time::Duration::from_secs(24 * 3600);
        for e in entries.flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > day);
            if old && e.file_type().is_ok_and(|t| t.is_dir()) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let dir = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(&base)
        .map_err(crate::io(&base))?;
    Ok(dir.keep())
}

/// Creates a package from `id` in WinGet: downloads its installer, creates the package
/// from it as [`crate::new_package`] does, with the publisher, name and version the
/// manifest gives (what `req` names wins), and puts the manifest's switches and uninstall
/// key into the steps and detection.
pub fn new_package(
    company: &adtwrap_workspace::Company,
    id: &str,
    version: Option<&str>,
    installer_type: Option<&str>,
    req: NewRequest,
    env: &Env,
) -> Result<NewPackage> {
    let dir = download_dir()?;
    let got = download(id, version, req.arch, installer_type, &dir);
    let result = got.and_then(|d| from_download(company, &d, req, env));
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// Creates the package from an installer [`download`] kept.
pub fn from_download(
    company: &adtwrap_workspace::Company,
    d: &Download,
    mut req: NewRequest,
    env: &Env,
) -> Result<NewPackage> {
    let m = &d.manifest;
    req.installer = Some(d.installer.clone());
    // The manifest knows the application's architecture; an EXE's stub is often 32-bit
    // whatever it installs.
    if req.arch.is_none() {
        req.arch = match m.architecture.as_deref() {
            Some("x64") => Some(Arch::X64),
            Some("x86") => Some(Arch::X86),
            Some("arm64") => Some(Arch::Arm64),
            _ => None,
        };
    }
    let typed = |v: &Option<String>| v.as_ref().is_some_and(|v| !v.trim().is_empty());
    let mut from_manifest = Vec::new();
    for (field, slot, value) in [
        ("app.vendor", &mut req.vendor, &m.publisher),
        ("app.name", &mut req.name, &m.name),
        ("app.version", &mut req.version, &m.version),
    ] {
        if !typed(slot) {
            *slot = Some(value.clone());
            from_manifest.push(field);
        }
    }
    let mut made = crate::new_package(company, &req, env)?;
    let source = format!("WinGet manifest {}", m.id);
    for field in from_manifest {
        made.provenance.insert(field.into(), source.clone());
    }
    let mut pd = adtwrap_core::ProjectDir::open(&made.project_dir)?;
    let changes = apply_manifest(&mut pd.project, m, made.installer.as_ref());
    for (field, why) in &changes {
        made.provenance.insert(field.clone(), why.clone());
    }
    if !changes.is_empty() {
        crate::project::save_project(&made.project_dir, &pd.project)?;
    }
    made.notes.push(format!(
        "Downloaded by winget from {}; its SHA-256 {} matched the manifest.",
        m.installer_url.as_deref().unwrap_or("the manifest's URL"),
        m.installer_sha256.as_deref().unwrap_or("(not given)")
    ));
    record_source(&made, m);
    Ok(made)
}

/// What the manifest adds to a project made from its installer: an EXE's silent switches
/// and the uninstall key it registers. The fields changed, each with where it came from.
fn apply_manifest(
    p: &mut adtwrap_types::Project,
    m: &Manifest,
    info: Option<&adtwrap_inspect::InstallerInfo>,
) -> Vec<(String, String)> {
    let mut changed = Vec::new();
    let why = format!("WinGet manifest {}", m.id);
    let kind = info.map(|i| i.kind);
    let switches = m
        .silent
        .as_deref()
        .or(m.silent_with_progress.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let custom = m.custom.as_deref().map(str::trim).filter(|s| !s.is_empty());
    match kind {
        Some(adtwrap_inspect::InstallerKind::Exe) => {
            let args = [switches, custom]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ");
            if !args.is_empty()
                && let Some(step) = p.install.first_mut()
                && step.command.as_deref() == Some("Start-ADTProcess")
            {
                step.params
                    .insert("ArgumentList".into(), ParamValue::from(args.as_str()));
                changed.push(("install[0]".into(), format!("{why} silent switches")));
            }
            if let Some(name) = m.display_name.as_deref().filter(|n| !n.trim().is_empty())
                && let Some(step) = p.uninstall.first_mut()
                && step.command.as_deref() == Some("Uninstall-ADTApplication")
            {
                step.params.insert("Name".into(), ParamValue::from(name));
                changed.push((
                    "uninstall[0]".into(),
                    format!("{why} Add/Remove Programs name"),
                ));
            }
            if let Some(code) = m.product_code.as_deref().filter(|c| uninstall_key_ok(c)) {
                for rule in &mut p.detection {
                    if let DetectionRule::Registry { key, wow6432, .. } = rule
                        && key.contains("<key written by the installer>")
                    {
                        *key =
                            format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{code}");
                        *wow6432 = m.architecture.as_deref() == Some("x86");
                        changed.push(("detection[0]".into(), format!("{why} uninstall key")));
                    }
                }
            }
        }
        Some(adtwrap_inspect::InstallerKind::Msi) => {
            if let Some(c) = custom
                && let Some(step) = p.install.first_mut()
                && step.command.as_deref() == Some("Start-ADTMsiProcess")
                && !step.params.contains_key("AdditionalArgumentList")
            {
                step.params
                    .insert("AdditionalArgumentList".into(), ParamValue::from(c));
                changed.push((
                    "install[0].AdditionalArgumentList".into(),
                    format!("{why} custom switches"),
                ));
            }
        }
        _ => {}
    }
    changed
}

/// An uninstall key name from a manifest: one registry key name, no path.
fn uninstall_key_ok(code: &str) -> bool {
    let c = code.trim();
    !c.is_empty() && c.len() <= 255 && !c.contains(['\\', '/']) && !c.chars().any(char::is_control)
}

/// Notes the WinGet source in the package's NOTES.md, for whoever packages the next version.
fn record_source(made: &NewPackage, m: &Manifest) {
    let Some(dir) = made.project_dir.parent() else {
        return;
    };
    let notes = dir
        .join(adtwrap_workspace::package::DOCUMENTATION)
        .join(adtwrap_workspace::package::NOTES);
    let mut text = std::fs::read_to_string(&notes).unwrap_or_default();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!(
        "\n## Source: WinGet\n\n- Package: `{}` {}\n",
        m.id, m.version
    ));
    for (label, value) in [
        ("Installer", m.installer_url.as_deref()),
        ("SHA-256", m.installer_sha256.as_deref()),
        ("Type", m.installer_type.as_deref()),
        ("Silent switches", m.silent.as_deref()),
        ("Licence", m.license.as_deref()),
        ("Homepage", m.homepage.as_deref()),
    ] {
        if let Some(v) = value {
            text.push_str(&format!("- {label}: `{v}`\n"));
        }
    }
    // Best effort, and through no link.
    let version = dir.parent().unwrap_or(dir);
    let _ = adtwrap_core::Inside::new(version).write(&notes, text.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEVEN_ZIP: &str = r#"PackageIdentifier: 7zip.7zip
PackageVersion: 26.06
Tags:
- archive
PackageLocale: en-US
ShortDescription: A file archiver with a high compression ratio.
License: LGPL-2.1
PackageName: 7-Zip
PackageUrl: https://7-zip.org/download.html
Publisher: Igor Pavlov
Localization:
- PackageLocale: zh-CN
  ShortDescription: "other"
Installers:
- Architecture: x64
  InstallerType: wix
  InstallerSha256: 6dc822569e777d9a3ecd5ffcbc22b55600af87e6c5d9810a64e8566cf5a4af9f
  InstallerUrl: https://github.com/ip7z/7zip/releases/download/26.06/7z2606-x64.msi
  Scope: machine
  ProductCode: '{23170F69-40C1-2702-2606-000001000000}'
  AppsAndFeaturesEntries:
  - UpgradeCode: '{23170F69-40C1-2702-0000-000004000000}'
  InstallerSwitches:
    Silent: /quiet /norestart
    SilentWithProgress: /passive /norestart
    Log: /log "<LOGPATH>"
  InstallationMetadata:
    DefaultInstallLocation: '%ProgramFiles%\7-Zip'
- Architecture: x86
  InstallerType: exe
  InstallerUrl: https://example.com/other.exe
  InstallerSwitches:
    Silent: /S
ManifestVersion: 1.28.0
ManifestType: merged
"#;

    #[test]
    fn the_manifest_gives_the_first_installer_and_its_switches() {
        let m = parse_manifest(SEVEN_ZIP);
        assert_eq!(m.id, "7zip.7zip");
        assert_eq!(m.version, "26.06");
        assert_eq!(m.name, "7-Zip");
        assert_eq!(m.publisher, "Igor Pavlov");
        assert_eq!(
            m.description.as_deref(),
            Some("A file archiver with a high compression ratio.")
        );
        assert_eq!(m.license.as_deref(), Some("LGPL-2.1"));
        assert_eq!(m.installer_type.as_deref(), Some("wix"));
        assert_eq!(m.architecture.as_deref(), Some("x64"));
        assert_eq!(
            m.installer_url.as_deref(),
            Some("https://github.com/ip7z/7zip/releases/download/26.06/7z2606-x64.msi")
        );
        assert_eq!(
            m.product_code.as_deref(),
            Some("{23170F69-40C1-2702-2606-000001000000}")
        );
        assert_eq!(m.silent.as_deref(), Some("/quiet /norestart"));
        assert_eq!(
            m.silent_with_progress.as_deref(),
            Some("/passive /norestart")
        );
    }

    #[test]
    fn an_exe_manifest_gives_switches_and_the_uninstall_key() {
        let m = parse_manifest(
            "PackageIdentifier: Notepad++.Notepad++\nPackageVersion: 8.9.9\nPackageName: Notepad++\nPublisher: Notepad++ Team\nInstallers:\n- Architecture: x86\n  InstallerType: nullsoft\n  InstallerUrl: https://example.com/npp.8.9.9.Installer.exe\n  InstallerSwitches:\n    Silent: /S\n    Custom: /noUpdater\n  ProductCode: Notepad++\n  AppsAndFeaturesEntries:\n  - DisplayName: Notepad++ (32-bit x86)\n",
        );
        assert_eq!(m.silent.as_deref(), Some("/S"));
        assert_eq!(m.custom.as_deref(), Some("/noUpdater"));
        assert_eq!(m.product_code.as_deref(), Some("Notepad++"));
        assert_eq!(m.display_name.as_deref(), Some("Notepad++ (32-bit x86)"));
        assert_eq!(m.architecture.as_deref(), Some("x86"));
    }

    #[test]
    fn search_results_are_read_by_column() {
        let text = "Name                               Id                        Version         Match\n------------------------------------------------------------------------------------------\n7-Zip                              7zip.7zip                 26.06           Moniker: 7zip\nNanaZip                            M2Team.NanaZip            7.0.1882.0      Tag: 7zip\nnot a row\n";
        assert_eq!(
            parse_search(text),
            vec![
                Hit {
                    name: "7-Zip".into(),
                    id: "7zip.7zip".into(),
                    version: "26.06".into()
                },
                Hit {
                    name: "NanaZip".into(),
                    id: "M2Team.NanaZip".into(),
                    version: "7.0.1882.0".into()
                },
            ]
        );
    }

    #[test]
    fn winget_is_started_only_from_the_users_windowsapps() {
        let local = tempfile::tempdir().unwrap();
        assert_eq!(winget_in(local.path()), None);
        let apps = local.path().join("Microsoft").join("WindowsApps");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(apps.join("winget.exe"), "").unwrap();
        assert_eq!(winget_in(local.path()), Some(apps.join("winget.exe")));
        // Relative to whatever folder adtwrap was started in.
        assert_eq!(winget_in(Path::new("")), None);
        assert_eq!(winget_in(Path::new(".")), None);
        if let Ok(cmd) = winget() {
            assert!(Path::new(cmd.get_program()).is_absolute());
        }
    }

    #[test]
    fn progress_drawing_is_dropped() {
        assert_eq!(
            lines("  - \r  \\ \r  | \rFound 7-Zip\n  ████▒▒ 1 MB\nDone\n"),
            "Found 7-Zip\nDone"
        );
    }

    #[test]
    fn ids_and_versions_are_checked_before_winget_sees_them() {
        assert!(check_id("7zip.7zip").is_ok());
        assert!(check_id("Notepad++.Notepad++").is_ok());
        assert!(check_id("--source=evil").is_err());
        assert!(check_id("a b.c").is_err());
        assert!(check_id("nodot").is_err());
        assert!(check_version("26.06").is_ok());
        assert!(check_version("1.0 --ignore-security-hash").is_err());
    }

    #[test]
    fn the_installer_keeps_its_publishers_file_name() {
        let m = parse_manifest(SEVEN_ZIP);
        let kept = Path::new("7-Zip_26.06_Machine_X64_wix_en-US.msi");
        assert_eq!(original_name(&m, kept).as_deref(), Some("7z2606-x64.msi"));
        let mut other = m.clone();
        other.installer_url = Some("https://x/download?file=a.exe".into());
        assert_eq!(original_name(&other, kept), None);
    }

    #[test]
    fn an_msi_is_asked_for_before_anything_else() {
        assert_eq!(PREFERRED_TYPES, [Some("msi"), Some("wix"), None]);
        assert!(check_installer_type("MSI").is_ok());
        assert!(check_installer_type("exe; calc").is_err());
    }

    #[test]
    fn uninstall_keys_are_one_name() {
        assert!(uninstall_key_ok("Notepad++"));
        assert!(uninstall_key_ok("{23170F69-40C1-2702-2606-000001000000}"));
        assert!(!uninstall_key_ok(r"..\..\Run"));
        assert!(!uninstall_key_ok(""));
    }
}
