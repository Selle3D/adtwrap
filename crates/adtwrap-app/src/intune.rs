//! Publishing to Intune through Microsoft Graph, signed in as the packager with the
//! company's app registration (`[intune] tenant_id` and `client_id` in `company.toml`).
//!
//! The `.intunewin` file on the share is not uploaded: it is encrypted, so it cannot be
//! checked against the build's manifest. Instead `Release\PSADT` is copied out of the share
//! file by file against the manifest's SHA-256 list, as for Configuration Manager, and packed
//! again in a folder only this user can write. The detection script must be the one adtwrap
//! generates for the project. What Intune gets is therefore exactly what was built.
//!
//! The refresh token is kept in Credential Manager (`adtwrap:<company>:intune`, split over
//! `…:intune:1`, `…:intune:2` and so on when it is longer than one credential holds); the
//! access token only lives in memory.

use std::path::{Component, Path};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use adtwrap_core::ProjectDir;
use adtwrap_intune::auth::{Client, Tokens};
use adtwrap_intune::graph::{
    self, Delivery, Dependency, Graph, NativeRule, Progress, RequirementScript, Supersedence,
    Win32App,
};
use adtwrap_intune::http::System;
use adtwrap_types::{DetectionRule, FileCheck, RegistryCheck, VersionOp};
use adtwrap_workspace::{Company, PackagePath, Settings, secret};

use crate::{Env, Error, Result};

/// How long the browser sign-in may take.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Largest icon sent to Intune; the admin center takes small logos.
const MAX_ICON: u64 = 1 << 20;

/// Characters of the token per credential: a credential holds 2560 bytes, stored as UTF-16.
const PART: usize = 1200;

fn target(company: &Company) -> String {
    secret::target(&company.name, "intune")
}

/// The company's tenant and app registration, or why they cannot be used.
pub fn client(company: &Company) -> Result<Client> {
    let i = &company.config.intune;
    let (Some(tenant), Some(client_id)) = (
        i.tenant_id.as_deref().filter(|s| !s.trim().is_empty()),
        i.client_id.as_deref().filter(|s| !s.trim().is_empty()),
    ) else {
        return Err(Error::Other(format!(
            "Set the Tenant ID and the App registration (client ID) of {} in Settings → \
             Publishing before publishing to Intune.",
            company.name
        )));
    };
    Client::new(tenant, client_id).map_err(|e| Error::Other(format!("{e} (Settings → Publishing)")))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Stored {
    #[serde(default)]
    account: Option<String>,
    /// The client the token belongs to; a changed app registration needs a new sign-in.
    #[serde(default)]
    client: String,
    parts: usize,
}

fn client_key(c: &Client, company: &Company) -> String {
    format!(
        "{}/{}",
        c.tenant(),
        company
            .config
            .intune
            .client_id
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
    )
}

/// Sign-ins of companies that do not remember them (`[intune] remember_sign_in = false`):
/// held by this process only, gone when it ends. Keyed by the Credential Manager name.
static MEMORY: std::sync::Mutex<Vec<(String, Stored, String)>> = std::sync::Mutex::new(Vec::new());

fn memory() -> std::sync::MutexGuard<'static, Vec<(String, Stored, String)>> {
    MEMORY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn save(company: &Company, client: &Client, t: &Tokens) -> Result<()> {
    let Some(refresh) = &t.refresh_token else {
        return Ok(());
    };
    let base = target(company);
    if !company.config.intune.remembers_sign_in() {
        // Also drops a sign-in remembered before the setting was turned off.
        clear(company)?;
        let head = Stored {
            account: t.account.clone(),
            client: client_key(client, company),
            parts: 0,
        };
        memory().push((base, head, refresh.clone()));
        return Ok(());
    }
    let chunks: Vec<String> = refresh
        .chars()
        .collect::<Vec<_>>()
        .chunks(PART)
        .map(|c| c.iter().collect())
        .collect();
    clear(company)?;
    for (i, c) in chunks.iter().enumerate() {
        secret::set(&format!("{base}:{}", i + 1), "adtwrap", c)?;
    }
    let head = Stored {
        account: t.account.clone(),
        client: client_key(client, company),
        parts: chunks.len(),
    };
    secret::set(
        &base,
        t.account.as_deref().unwrap_or("adtwrap"),
        &serde_json::to_string(&head).expect("serialises"),
    )?;
    Ok(())
}

fn load(company: &Company, client: &Client) -> Result<Option<(Stored, String)>> {
    let base = target(company);
    if !company.config.intune.remembers_sign_in() {
        // A sign-in remembered before the setting was turned off goes at the first look.
        clear_stored(&base)?;
        let key = client_key(client, company);
        return Ok(memory()
            .iter()
            .find(|(b, head, _)| *b == base && head.client == key)
            .map(|(_, head, token)| {
                (
                    Stored {
                        account: head.account.clone(),
                        client: head.client.clone(),
                        parts: 0,
                    },
                    token.clone(),
                )
            }));
    }
    let Some(head) = secret::get(&base)? else {
        return Ok(None);
    };
    let Ok(head) = serde_json::from_str::<Stored>(&head) else {
        return Ok(None);
    };
    if head.client != client_key(client, company) {
        return Ok(None);
    }
    let mut token = String::new();
    for i in 1..=head.parts {
        match secret::get(&format!("{base}:{i}"))? {
            Some(p) => token.push_str(&p),
            None => return Ok(None),
        }
    }
    Ok(Some((head, token)))
}

fn clear(company: &Company) -> Result<()> {
    let base = target(company);
    memory().retain(|(b, _, _)| *b != base);
    clear_stored(&base)
}

/// Removes the sign-in kept in Credential Manager under `base` and its parts.
fn clear_stored(base: &str) -> Result<()> {
    if let Some(head) = secret::get(base)?
        && let Ok(head) = serde_json::from_str::<Stored>(&head)
    {
        for i in 1..=head.parts.max(1) {
            secret::delete(&format!("{base}:{i}"))?;
        }
    }
    // Parts left from a longer token, if the head was lost.
    for i in 1..=8 {
        secret::delete(&format!("{base}:{i}"))?;
    }
    secret::delete(base)?;
    Ok(())
}

/// Who is signed in to Intune for `company`: as this computer remembers it, or as this
/// process does when the company does not remember sign-ins.
pub fn account(company: &Company) -> Option<String> {
    let c = client(company).ok()?;
    let (head, _) = load(company, &c).ok()??;
    Some(head.account.unwrap_or_else(|| "signed in".into()))
}

/// Signs in in the default browser and remembers the sign-in. Returns the account.
pub fn sign_in(company: &Company, cancel: &AtomicBool) -> Result<Option<String>> {
    sign_in_noting(company, cancel, &|| {})
}

/// Like [`sign_in`]; `opened` is told once the browser has been asked to open, so a log
/// can say so when it is true.
pub fn sign_in_noting(
    company: &Company,
    cancel: &AtomicBool,
    opened: &dyn Fn(),
) -> Result<Option<String>> {
    let c = client(company)?;
    let open = |url: &str| {
        adtwrap_intune::auth::open_browser(url)?;
        opened();
        Ok(())
    };
    let t = c
        .sign_in(&System, &open, cancel, SIGN_IN_TIMEOUT)
        .map_err(|e| Error::Other(e.to_string()))?;
    save(company, &c, &t)?;
    Ok(t.account)
}

/// Forgets the sign-in.
pub fn sign_out(company: &Company) -> Result<()> {
    clear(company)
}

/// An access token from the remembered sign-in; `None` when there is none or it no longer
/// works, and the packager must sign in.
pub fn access_token(company: &Company) -> Result<Option<String>> {
    let c = client(company)?;
    let Some((_, refresh)) = load(company, &c)? else {
        return Ok(None);
    };
    match c.refresh(&System, &refresh) {
        Ok(t) => {
            // Entra hands out a new refresh token with each use.
            save(company, &c, &t)?;
            Ok(Some(t.access_token))
        }
        // Only a refused grant ends the sign-in; a busy service or a proxy keeps it.
        Err(graph::Error::Auth(_)) => {
            clear(company)?;
            Ok(None)
        }
        Err(e) => Err(Error::Other(e.to_string())),
    }
}

/// The Intune app the closest earlier version of this application was published as.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Previous {
    pub version: String,
    pub app_id: String,
}

/// The newest earlier version of `package`'s application that was published to Intune by
/// adtwrap, if any.
pub fn previous(package: &PackagePath) -> Option<Previous> {
    let mine = &package.version;
    package
        .siblings()
        .into_iter()
        .filter(|v| {
            // Earlier only: sorted newest first, this version comes before it.
            let mut pair = [v.clone(), mine.clone()];
            adtwrap_workspace::package::sort_versions_desc(&mut pair);
            pair[0] == *mine && v != mine
        })
        .find_map(|v| {
            let p = PackagePath {
                version: v.clone(),
                ..package.clone()
            };
            adtwrap_workspace::index::published(&p)
                .into_iter()
                .rev()
                .find(|e| e.to == INTUNE && e.id.as_deref().is_some_and(is_guid))
                .and_then(|e| e.id)
                .map(|app_id| Previous { version: v, app_id })
        })
}

/// Intune app ids are GUIDs; anything else in `published.json` is not one.
fn is_guid(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts
            .iter()
            .all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// What `published.json` calls Intune.
pub const INTUNE: &str = "Intune";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Supersede {
    Update,
    Replace,
    Off,
}

/// What a publish did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub app_id: String,
    pub url: String,
    pub superseded: Option<Previous>,
    pub warnings: Vec<String>,
}

/// Publishes the package in `project_dir` to Intune. `token` is asked for an access token
/// (see [`access_token`]) once the package is checked and packed, so a large package does
/// not use up the token's lifetime before the upload starts.
#[allow(clippy::too_many_arguments)]
pub fn publish(
    settings: &Settings,
    company: &Company,
    project_dir: &Path,
    env: &Env,
    token: &mut dyn FnMut() -> Result<String>,
    supersede: Supersede,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<Outcome> {
    let settings = &crate::effective(settings, company);
    if !settings.features.intune {
        return Err(Error::Other(
            "Intune is switched off in Settings → Publishing.".into(),
        ));
    }
    let pd = ProjectDir::open(project_dir)?;
    // Held while it publishes and records it, so a command-line publish does not write
    // into a package a colleague has open.
    let _lock = crate::hold(&pd.root, env)?;
    let package = PackagePath::from_project_dir(&company.root, &pd.root).ok_or_else(|| {
        Error::Other(format!(
            "{} is not a Project folder inside {}",
            pd.root.display(),
            company.root.display()
        ))
    })?;
    let project = &pd.project;

    progress(Progress::Step(
        "Checking the build against its manifest".into(),
    ));
    let dir = crate::publish::private_dir("adtwrap-intune-")?;
    let checked = crate::publish::checked_copy(company, project, &package, env, dir.path())?;
    progress(Progress::Step("Packing the checked copy".into()));
    let package_name = adtwrap_gen::package_name(&settings.package_pattern, &project.app);
    let file_name = format!("{package_name}.intunewin");
    let intunewin = dir.path().join(&file_name);
    adtwrap_intune::pack(&checked.content, "Invoke-AppDeployToolkit.exe", &intunewin)
        .map_err(|e| Error::Other(format!("Intune package: {e}")))?;

    let mut warnings = Vec::new();
    let mut app = win32_app(
        project,
        &pd.root,
        file_name,
        checked.detection_text,
        &mut warnings,
    );
    // Before signing in: a dependency that names nothing stops here, not after the upload.
    // With an approval required, they are the apps the approved build names.
    let targets = if crate::approval::required(company) {
        Some(crate::resolved::checked(
            settings,
            company,
            &package,
            project,
            &checked.manifest,
            crate::resolved::Tool::Intune,
        )?)
    } else {
        None
    };
    app.delivery = delivery(
        company,
        &package,
        &project.intune_delivery(),
        targets.as_ref(),
    )?;
    if project.intune.native_detection == Some(true) && !project.has_variant_detection() {
        app.detection_rules = native_rules(&project.detection, &mut warnings);
    }
    for w in &warnings {
        progress(Progress::Warning(w.clone()));
    }

    let previous = match supersede {
        Supersede::Off => None,
        _ => previous(&package),
    };
    let kind = match supersede {
        Supersede::Replace => Supersedence::Replace,
        _ => Supersedence::Update,
    };
    progress(Progress::Step("Signing in to Intune".into()));
    let first = token()?;
    let mut renew = || token().map_err(|e| e.to_string());
    let g = Graph::new(&System, first, cancel).renewing(&mut renew);
    let published = g
        .publish(
            &app,
            &intunewin,
            previous.as_ref().map(|p| (p.app_id.as_str(), kind)),
            progress,
        )
        .map_err(|e| Error::Other(e.to_string()))?;
    crate::publish::record(
        company,
        &package,
        INTUNE,
        Some(published.app_id.clone()),
        env,
    );
    warnings.extend(published.warnings);
    // One gone from Intune or not an earlier version of this app was warned about.
    let superseded = previous.filter(|_| published.superseded);
    Ok(Outcome {
        url: graph::admin_center_url(&published.app_id),
        app_id: published.app_id,
        superseded,
        warnings,
    })
}

/// What Intune is told, from the same values the admin center table shows.
fn win32_app(
    project: &adtwrap_types::Project,
    project_root: &Path,
    file_name: String,
    detection_script: String,
    warnings: &mut Vec<String>,
) -> Win32App {
    use adtwrap_gen::docs::ReturnCodeType as R;
    let a = adtwrap_gen::docs::intune_app(project);
    let icon_png = a
        .icon
        .as_deref()
        .and_then(|rel| match read_icon(project_root, rel) {
            Ok(png) => Some(png),
            Err(why) => {
                warnings.push(format!("The icon was not sent to Intune: {why}."));
                None
            }
        });
    let information_url = a.information_url.filter(|u| {
        let ok = u.starts_with("https://") || u.starts_with("http://");
        if !ok {
            warnings.push(format!(
                "The information URL \"{u}\" is not an http or https address; it was left out."
            ));
        }
        ok
    });
    Win32App {
        display_name: a.name,
        description: a.description,
        publisher: a.publisher,
        version: a.version,
        information_url,
        notes: a.notes,
        categories: a.categories,
        icon_png,
        file_name,
        install_command: a.install_command,
        uninstall_command: a.uninstall_command,
        run_as_system: a.run_as_system,
        return_codes: a
            .return_codes
            .into_iter()
            .map(|(c, t)| {
                (
                    c,
                    match t {
                        R::Success => "success",
                        R::SoftReboot => "softReboot",
                        R::HardReboot => "hardReboot",
                        R::Retry => "retry",
                        R::Failed => "failed",
                    }
                    .to_string(),
                )
            })
            .collect(),
        architectures: project.os_architectures().join(","),
        min_windows_release: a.min_windows_release,
        detection_script,
        detection_rules: Vec::new(),
        delivery: Delivery::default(),
    }
}

/// The package's Intune delivery settings as Intune takes them; dependencies named by
/// package are resolved to the Intune app their newest published version became, or are what
/// `targets` says.
pub(crate) fn delivery(
    company: &Company,
    package: &PackagePath,
    d: &adtwrap_types::IntuneDelivery,
    targets: Option<&crate::resolved::Targets>,
) -> Result<Delivery> {
    let dependencies = d
        .dependencies
        .iter()
        .map(|dep| dependency(company, package, dep, targets))
        .collect::<Result<Vec<_>>>()?;
    Ok(Delivery {
        max_run_minutes: d.max_run_minutes,
        restart: d.restart.map(|r| r.graph().to_string()),
        min_free_disk_mb: d.min_free_disk_mb,
        min_memory_mb: d.min_memory_mb,
        min_processors: d.min_processors,
        min_cpu_mhz: d.min_cpu_mhz,
        requirement_scripts: d
            .requirement_scripts
            .iter()
            .map(|r| RequirementScript {
                name: r.name.trim().to_string(),
                script: r.script.clone(),
                run_as_32bit: r.run_as_32bit,
            })
            .collect(),
        dependencies,
    })
}

/// The Intune app a dependency names.
fn dependency(
    company: &Company,
    package: &PackagePath,
    dep: &adtwrap_types::IntuneDependency,
    targets: Option<&crate::resolved::Targets>,
) -> Result<Dependency> {
    let auto_install = dep.auto_install;
    if let Some(id) = dep
        .app_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !is_guid(id) {
            return Err(Error::Other(format!(
                "The dependency \"{id}\" is not an Intune app id"
            )));
        }
        return Ok(Dependency {
            app_id: id.to_string(),
            label: id.to_string(),
            auto_install,
            name: None,
        });
    }
    let named = dep.package.as_deref().map(str::trim).unwrap_or_default();
    if let Some(targets) = targets {
        let app = targets
            .get(named)
            .and_then(|t| t.intune.clone())
            .ok_or_else(|| {
                Error::Other(format!(
                    "{named} was not published to Intune when the package was built; publish it, then build the package again and have it approved"
                ))
            })?;
        return Ok(Dependency {
            app_id: app.app_id,
            label: named.to_string(),
            auto_install,
            name: Some(app.name),
        });
    }
    let (version, app) = newest_published(company, package, named)?;
    Ok(Dependency {
        app_id: app.app_id,
        label: version,
        auto_install,
        name: None,
    })
}

/// The Intune app that `named` (`Vendor\App`, its newest published version, or
/// `Vendor\App\Version`) became, for a dependency of `package`.
pub(crate) fn published_app(
    company: &Company,
    package: &PackagePath,
    named: &str,
) -> Result<crate::resolved::IntuneApp> {
    newest_published(company, package, named).map(|(_, app)| app)
}

/// The version (`Vendor\App\Version`) and the Intune app it became.
fn newest_published(
    company: &Company,
    package: &PackagePath,
    named: &str,
) -> Result<(String, crate::resolved::IntuneApp)> {
    let parts: Vec<&str> = named
        .split(['\\', '/'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    let (vendor, app, version) = match parts.as_slice() {
        [v, a] => (*v, *a, None),
        [v, a, n] => (*v, *a, Some(*n)),
        _ => {
            return Err(Error::Other(format!(
                "The dependency \"{named}\" is not Vendor\\App or Vendor\\App\\Version"
            )));
        }
    };
    let probe = PackagePath::new(&company.root, vendor, app, version.unwrap_or("0"))?;
    if probe.vendor.eq_ignore_ascii_case(&package.vendor)
        && probe.app.eq_ignore_ascii_case(&package.app)
    {
        return Err(Error::Other(format!(
            "{named} is this application; an earlier version is superseded, not a dependency"
        )));
    }
    let versions: Vec<String> = match version {
        Some(v) => vec![probe.version.clone()]
            .into_iter()
            .filter(|_| !v.is_empty())
            .collect(),
        None => probe.siblings(),
    };
    versions
        .into_iter()
        .find_map(|v| {
            let p = PackagePath {
                version: v.clone(),
                ..probe.clone()
            };
            adtwrap_workspace::index::published(&p)
                .into_iter()
                .rev()
                .find(|e| e.to == INTUNE && e.id.as_deref().is_some_and(is_guid))
                .and_then(|e| e.id)
                .map(|app_id| {
                    // What a publish calls it in Intune.
                    let name = ProjectDir::open(&p.project())
                        .map(|pd| adtwrap_gen::docs::intune_app(&pd.project).name)
                        .unwrap_or_default();
                    (
                        format!("{}\\{}\\{v}", probe.vendor, probe.app),
                        crate::resolved::IntuneApp { app_id, name },
                    )
                })
        })
        .ok_or_else(|| {
            Error::Other(format!(
                "{named} has no version published to Intune from adtwrap; publish it first, or give its Intune app id"
            ))
        })
}

/// Intune's own rules for the package's detection, when every rule has one; otherwise
/// none, with a warning, and the detection script is used.
pub fn native_rules(rules: &[DetectionRule], warnings: &mut Vec<String>) -> Vec<NativeRule> {
    let mut out = Vec::new();
    for (n, rule) in rules.iter().enumerate() {
        match native(rule) {
            Ok(r) => out.push(r),
            Err(why) => {
                warnings.push(format!(
                    "Detection is sent as the script: rule {} {why}.",
                    n + 1
                ));
                return Vec::new();
            }
        }
    }
    out
}

fn operator(op: VersionOp) -> String {
    match op {
        VersionOp::Equals => "equal",
        VersionOp::NotEquals => "notEqual",
        VersionOp::GreaterThan => "greaterThan",
        VersionOp::GreaterThanOrEqual => "greaterThanOrEqual",
        VersionOp::LessThan => "lessThan",
        VersionOp::LessThanOrEqual => "lessThanOrEqual",
    }
    .into()
}

/// One rule as Intune's own, or why it cannot be one.
fn native(rule: &DetectionRule) -> std::result::Result<NativeRule, &'static str> {
    let given = |v: &Option<String>| {
        v.as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    match rule {
        DetectionRule::Msi {
            product_code,
            version,
            op,
        } => Ok(NativeRule::ProductCode {
            product_code: product_code.trim().to_string(),
            version: given(version).map(|v| (operator(*op), v)),
        }),
        DetectionRule::Registry {
            hive,
            key,
            value,
            check,
            data,
            wow6432,
        } => {
            if !matches!(
                hive.to_ascii_uppercase().as_str(),
                "HKLM" | "HKEY_LOCAL_MACHINE"
            ) {
                return Err("reads a hive other than HKLM, which Intune's rule cannot");
            }
            let value = given(value);
            let data = given(data);
            let (operation, op, compare) = match check {
                RegistryCheck::Exists => ("exists", "notConfigured".to_string(), None),
                RegistryCheck::NotExists => ("doesNotExist", "notConfigured".to_string(), None),
                RegistryCheck::StringEquals => ("string", "equal".to_string(), data),
                RegistryCheck::StringNotEquals => ("string", "notEqual".to_string(), data),
                RegistryCheck::Version(o) => ("version", operator(*o), data),
                RegistryCheck::Integer(o) => ("integer", operator(*o), data),
            };
            if op != "notConfigured" && (value.is_none() || compare.is_none()) {
                return Err("compares a registry value without a name or a value to compare with");
            }
            Ok(NativeRule::Registry {
                key_path: format!("HKEY_LOCAL_MACHINE\\{}", key.trim().trim_matches('\\')),
                value_name: value,
                check_32bit: *wow6432,
                operation: operation.into(),
                operator: op,
                value: compare,
            })
        }
        DetectionRule::File {
            path,
            file,
            check,
            value,
            wow6432,
        } => {
            // A folder is its parent and its own name, as the admin center asks for it.
            let (folder, name) = if file.trim().is_empty() {
                let p = path.trim().trim_end_matches('\\');
                match p.rsplit_once('\\') {
                    Some((parent, last)) if !last.is_empty() => {
                        (parent.to_string(), last.to_string())
                    }
                    _ => return Err("names no file or folder"),
                }
            } else {
                (path.trim().to_string(), file.trim().to_string())
            };
            let (operation, op, compare) = match check {
                FileCheck::Exists => ("exists", "notConfigured".to_string(), None),
                FileCheck::Version(o) => ("version", operator(*o), given(value)),
                FileCheck::SizeMb(o) => ("sizeInMB", operator(*o), given(value)),
                FileCheck::Modified(_) | FileCheck::Created(_) => {
                    return Err(
                        "compares a file date, which is kept in the script so it is read the same way",
                    );
                }
            };
            if op != "notConfigured" && compare.is_none() {
                return Err("compares a file with no value to compare with");
            }
            Ok(NativeRule::File {
                path: folder,
                name,
                check_32bit: *wow6432,
                operation: operation.into(),
                operator: op,
                value: compare,
            })
        }
        DetectionRule::Script { .. } => Err("is a script"),
    }
}

/// The project's icon, which must be a PNG inside the Project folder.
fn read_icon(project_root: &Path, rel: &str) -> std::result::Result<Vec<u8>, String> {
    let rel_path = Path::new(rel);
    if rel_path
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(format!("{rel} is not a path inside the Project folder"));
    }
    // Resolved, so a link or junction anywhere on the way cannot lead out of the folder.
    let root = std::fs::canonicalize(project_root).map_err(|e| format!("{rel}: {e}"))?;
    let path =
        std::fs::canonicalize(project_root.join(rel_path)).map_err(|e| format!("{rel}: {e}"))?;
    if !path.starts_with(&root) {
        return Err(format!("{rel} leads out of the Project folder"));
    }
    let file = std::fs::File::open(&path).map_err(|e| format!("{rel}: {e}"))?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(format!("{rel} is not a file"));
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(file, MAX_ICON + 1), &mut bytes)
        .map_err(|e| format!("{rel}: {e}"))?;
    if bytes.len() as u64 > MAX_ICON {
        return Err(format!("{rel} is larger than 1 MB"));
    }
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(format!("{rel} is not a PNG"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A refresh token longer than one credential holds is split and joined again, and
    /// signing out removes every part. Uses throwaway credentials of this user.
    /// The sign-in tests share the process's in-memory sign-ins and Credential Manager:
    /// one at a time, or one's sign-out can meet the other's sign-in.
    static CREDENTIALS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[cfg(windows)]
    #[test]
    fn long_tokens_round_trip_through_credential_manager() {
        let _one = CREDENTIALS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut company = Company {
            name: format!("adtwrap-test-{}", std::process::id()),
            root: std::env::temp_dir(),
            config: Default::default(),
        };
        company.config.intune.tenant_id = Some("contoso.onmicrosoft.com".into());
        company.config.intune.client_id = Some("72f988bf-86f1-41af-91ab-2d7cd011db47".into());
        let c = client(&company).unwrap();
        let long: String = (0..3000)
            .map(|i| char::from(b'a' + (i % 26) as u8))
            .collect();
        let t = Tokens {
            access_token: "A".into(),
            refresh_token: Some(long.clone()),
            expires_in: 3600,
            account: Some("pat@contoso.com".into()),
        };
        save(&company, &c, &t).unwrap();
        let (head, token) = load(&company, &c).unwrap().unwrap();
        assert_eq!(token, long);
        assert_eq!(head.parts, 3);
        assert_eq!(account(&company).as_deref(), Some("pat@contoso.com"));
        // Another app registration does not use this sign-in.
        let mut other = company.clone();
        other.config.intune.client_id = Some("00000000-0000-0000-0000-000000000001".into());
        assert!(load(&other, &client(&other).unwrap()).unwrap().is_none());
        sign_out(&company).unwrap();
        assert!(load(&company, &c).unwrap().is_none());
        assert!(
            secret::get(&format!("{}:1", target(&company)))
                .unwrap()
                .is_none()
        );
    }

    /// With `remember_sign_in = false` the sign-in lives in this process only: nothing is
    /// written to Credential Manager, and one remembered earlier is removed.
    #[test]
    fn a_company_can_keep_the_sign_in_in_memory_only() {
        let _one = CREDENTIALS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut company = Company {
            name: format!("adtwrap-test-mem-{}", std::process::id()),
            root: std::env::temp_dir(),
            config: Default::default(),
        };
        company.config.intune.tenant_id = Some("contoso.onmicrosoft.com".into());
        company.config.intune.client_id = Some("72f988bf-86f1-41af-91ab-2d7cd011db47".into());
        let c = client(&company).unwrap();
        let t = Tokens {
            access_token: "A".into(),
            refresh_token: Some("R".repeat(50)),
            expires_in: 3600,
            account: Some("pat@contoso.com".into()),
        };
        #[cfg(windows)]
        {
            save(&company, &c, &t).unwrap();
            assert!(secret::get(&target(&company)).unwrap().is_some());
        }
        company.config.intune.remember_sign_in = Some(false);
        // Turning it off forgets the remembered one at the first look, before any sign-in.
        assert!(load(&company, &c).unwrap().is_none());
        assert!(secret::get(&target(&company)).unwrap().is_none());
        save(&company, &c, &t).unwrap();
        assert!(secret::get(&target(&company)).unwrap().is_none());
        assert!(
            secret::get(&format!("{}:1", target(&company)))
                .unwrap()
                .is_none()
        );
        assert_eq!(load(&company, &c).unwrap().unwrap().1, "R".repeat(50));
        assert_eq!(account(&company).as_deref(), Some("pat@contoso.com"));
        sign_out(&company).unwrap();
        assert!(load(&company, &c).unwrap().is_none());
    }

    #[test]
    fn a_missing_tenant_points_to_settings() {
        let company = Company {
            name: "Contoso".into(),
            root: std::env::temp_dir(),
            config: Default::default(),
        };
        let e = client(&company).unwrap_err().to_string();
        assert!(e.contains("Settings → Publishing"), "{e}");
    }

    #[test]
    fn icons_must_be_png_files_inside_the_project() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("Assets")).unwrap();
        std::fs::write(root.join("Assets/AppIcon.png"), b"\x89PNG\r\n\x1a\nrest").unwrap();
        std::fs::write(root.join("Assets/AppIcon.ico"), b"\0\0\x01\0").unwrap();
        assert!(read_icon(root, "Assets/AppIcon.png").is_ok());
        assert!(
            read_icon(root, "Assets/AppIcon.ico")
                .unwrap_err()
                .contains("not a PNG")
        );
        assert!(read_icon(root, "../x.png").unwrap_err().contains("inside"));
        assert!(read_icon(root, "C:/x.png").is_err());
        assert!(read_icon(root, "Assets/none.png").is_err());
    }

    fn publish_record(p: &PackagePath, to: &str, id: Option<&str>) {
        std::fs::create_dir_all(p.project()).unwrap();
        std::fs::write(p.project().join("adtwrap.toml"), "").unwrap();
        adtwrap_workspace::index::record_published(
            p,
            adtwrap_workspace::index::Published {
                to: to.into(),
                when: "2026-11-01 10:00".into(),
                by: "pat".into(),
                id: id.map(str::to_string),
            },
        )
        .unwrap();
    }

    #[test]
    fn the_previous_version_is_the_newest_earlier_one_in_intune() {
        let tmp = tempfile::tempdir().unwrap();
        let at = |v: &str| PackagePath::new(tmp.path(), "Igor Pavlov", "7-Zip", v).unwrap();
        publish_record(
            &at("23.01"),
            INTUNE,
            Some("00000000-0000-0000-0000-000000000023"),
        );
        publish_record(
            &at("24.08"),
            INTUNE,
            Some("00000000-0000-0000-0000-000000002408"),
        );
        publish_record(&at("24.09"), "Configuration Manager", None);
        publish_record(
            &at("26.00"),
            INTUNE,
            Some("00000000-0000-0000-0000-000000000026"),
        );
        let this = at("25.01");
        std::fs::create_dir_all(this.project()).unwrap();
        assert_eq!(
            previous(&this),
            Some(Previous {
                version: "24.08".into(),
                app_id: "00000000-0000-0000-0000-000000002408".into()
            })
        );
        assert_eq!(previous(&at("23.01")), None);
    }

    /// A dependency named by package is the Intune app its newest published version
    /// became; one never published, the package itself or a bad id stops the publish.
    #[test]
    fn dependencies_are_found_by_package_or_id() {
        let tmp = tempfile::tempdir().unwrap();
        let company = Company {
            name: "Contoso".into(),
            root: tmp.path().into(),
            config: Default::default(),
        };
        let vc = |v: &str| PackagePath::new(tmp.path(), "Microsoft", "VC++", v).unwrap();
        publish_record(
            &vc("14.38"),
            INTUNE,
            Some("00000000-0000-0000-0000-000000001438"),
        );
        publish_record(
            &vc("14.40"),
            INTUNE,
            Some("00000000-0000-0000-0000-000000001440"),
        );
        publish_record(&vc("14.42"), "Configuration Manager", None);
        let this = PackagePath::new(tmp.path(), "Contoso", "Viewer", "1.0").unwrap();
        let dep = |package: Option<&str>, id: Option<&str>| adtwrap_types::IntuneDependency {
            package: package.map(str::to_string),
            app_id: id.map(str::to_string),
            auto_install: true,
        };

        let newest =
            dependency(&company, &this, &dep(Some(r"Microsoft\VC++"), None), None).unwrap();
        assert_eq!(newest.app_id, "00000000-0000-0000-0000-000000001440");
        assert!(newest.auto_install);
        let pinned = dependency(
            &company,
            &this,
            &dep(Some("Microsoft/VC++/14.38"), None),
            None,
        )
        .unwrap();
        assert_eq!(pinned.app_id, "00000000-0000-0000-0000-000000001438");
        let by_id = dependency(
            &company,
            &this,
            &dep(None, Some("11111111-2222-3333-4444-555555555555")),
            None,
        )
        .unwrap();
        assert_eq!(by_id.app_id, "11111111-2222-3333-4444-555555555555");

        for (bad, why) in [
            (
                dep(Some(r"Microsoft\VC++\14.42"), None),
                "no version published",
            ),
            (
                dep(Some(r"Microsoft\NotThere"), None),
                "no version published",
            ),
            (dep(Some("Microsoft"), None), "is not Vendor"),
            (dep(Some(r"Contoso\Viewer"), None), "is this application"),
            (dep(None, Some("not-a-guid")), "is not an Intune app id"),
        ] {
            let e = dependency(&company, &this, &bad, None)
                .unwrap_err()
                .to_string();
            assert!(e.contains(why), "{e}");
        }
    }

    /// With an approval, the app sent to Intune is the one the build names, whatever the
    /// dependency's folder says by then; one the build does not know stops the publish.
    #[test]
    fn an_approved_dependency_is_the_one_in_the_build() {
        use crate::resolved::{IntuneApp, Target, Targets};
        const APPROVED: &str = "00000000-0000-0000-0000-000000001440";
        const BY_ID: &str = "11111111-2222-3333-4444-555555555555";
        let tmp = tempfile::tempdir().unwrap();
        let company = Company {
            name: "Contoso".into(),
            root: tmp.path().into(),
            config: Default::default(),
        };
        let vc = PackagePath::new(tmp.path(), "Microsoft", "VC++", "14.42").unwrap();
        publish_record(&vc, INTUNE, Some("00000000-0000-0000-0000-000000000666"));
        let this = PackagePath::new(tmp.path(), "Contoso", "Viewer", "1.0").unwrap();
        let mut project = adtwrap_types::Project::new(adtwrap_types::App::new("V", "A", "1.0"));
        for (package, id, auto_install) in [
            (Some(r"Microsoft\VC++"), None, false),
            (None, Some(BY_ID), true),
        ] {
            project.dependencies.push(adtwrap_types::Dependency {
                package: package.map(str::to_string),
                intune_app_id: id.map(str::to_string),
                auto_install,
                ..Default::default()
            });
        }
        let d = project.intune_delivery();
        let targets = Targets::from([(
            r"Microsoft\VC++".to_string(),
            Target {
                intune: Some(IntuneApp {
                    app_id: APPROVED.into(),
                    name: "Microsoft VC++".into(),
                }),
                configmgr: None,
            },
        )]);
        let sent = delivery(&company, &this, &d, Some(&targets))
            .unwrap()
            .dependencies;
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].app_id, APPROVED);
        // Intune is asked whether the app is called this.
        assert_eq!(sent[0].name.as_deref(), Some("Microsoft VC++"));
        assert!(!sent[0].auto_install);
        assert_eq!((sent[1].app_id.as_str(), &sent[1].name), (BY_ID, &None));

        let not_there = Targets::from([(r"Microsoft\VC++".to_string(), Target::default())]);
        for targets in [Targets::new(), not_there] {
            let e = delivery(&company, &this, &d, Some(&targets))
                .unwrap_err()
                .to_string();
            assert!(e.contains("was not published to Intune when"), "{e}");
        }
    }

    /// Rules Intune has a rule of its own for become that rule; one it has not keeps the
    /// whole detection in the script.
    #[test]
    fn detection_becomes_intunes_own_rules_when_every_rule_can() {
        let msi = DetectionRule::Msi {
            product_code: "{23170F69-40C1-2702-2501-000001000000}".into(),
            version: Some("25.01".into()),
            op: VersionOp::GreaterThanOrEqual,
        };
        let file = DetectionRule::File {
            path: "%ProgramFiles%\\7-Zip".into(),
            file: "7z.exe".into(),
            check: FileCheck::Version(VersionOp::GreaterThanOrEqual),
            value: Some("25.1.0.0".into()),
            wow6432: false,
        };
        let folder = DetectionRule::File {
            path: "%ProgramFiles%\\7-Zip\\".into(),
            file: String::new(),
            check: FileCheck::Exists,
            value: None,
            wow6432: true,
        };
        let key = DetectionRule::Registry {
            hive: "HKLM".into(),
            key: "SOFTWARE\\7-Zip".into(),
            value: Some("Path".into()),
            check: RegistryCheck::StringEquals,
            data: Some(r"C:\Program Files\7-Zip\".into()),
            wow6432: false,
        };
        // The admin center table decides the same way publishing does.
        for r in [&msi, &file, &folder, &key] {
            assert_eq!(
                adtwrap_gen::docs::intune_native_ok(r),
                native(r).is_ok(),
                "{r:?}"
            );
        }
        let mut w = Vec::new();
        let rules = native_rules(&[msi, file, folder, key.clone()], &mut w);
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(rules.len(), 4);
        assert!(matches!(
            &rules[0],
            NativeRule::ProductCode { version: Some((op, v)), .. } if op == "greaterThanOrEqual" && v == "25.01"
        ));
        assert!(matches!(
            &rules[1],
            NativeRule::File { name, operation, .. } if name == "7z.exe" && operation == "version"
        ));
        assert!(matches!(
            &rules[2],
            NativeRule::File { path, name, check_32bit: true, .. } if path == "%ProgramFiles%" && name == "7-Zip"
        ));
        assert!(matches!(
            &rules[3],
            NativeRule::Registry { key_path, operation, value: Some(_), .. }
                if key_path == r"HKEY_LOCAL_MACHINE\SOFTWARE\7-Zip" && operation == "string"
        ));

        for (rule, why) in [
            (
                DetectionRule::Script {
                    script: "exit 0".into(),
                },
                "is a script",
            ),
            (
                DetectionRule::Registry {
                    hive: "HKCU".into(),
                    key: "Software\\X".into(),
                    value: None,
                    check: RegistryCheck::Exists,
                    data: None,
                    wow6432: false,
                },
                "other than HKLM",
            ),
            (
                DetectionRule::File {
                    path: "C:\\X".into(),
                    file: "a.exe".into(),
                    check: FileCheck::Modified(VersionOp::GreaterThan),
                    value: Some("2026-01-01".into()),
                    wow6432: false,
                },
                "file date",
            ),
        ] {
            assert!(!adtwrap_gen::docs::intune_native_ok(&rule));
            let mut w = Vec::new();
            assert!(native_rules(&[key.clone(), rule], &mut w).is_empty());
            assert!(w[0].contains("rule 2") && w[0].contains(why), "{w:?}");
        }
    }

    #[test]
    fn win32_app_follows_the_admin_center_values() {
        let mut app = adtwrap_types::App::new("Igor Pavlov", "7-Zip", "25.01");
        app.arch = adtwrap_types::Arch::X86;
        let p = adtwrap_types::Project::new(app);
        let mut w = Vec::new();
        let a = win32_app(
            &p,
            Path::new("."),
            "x.intunewin".into(),
            "exit 0".into(),
            &mut w,
        );
        assert_eq!(a.display_name, "Igor Pavlov 7-Zip");
        assert_eq!(a.architectures, "x86,x64");
        assert!(a.return_codes.contains(&(1618, "retry".into())));
        assert_eq!(a.min_windows_release, "1607");
        assert!(w.is_empty());
    }
}
