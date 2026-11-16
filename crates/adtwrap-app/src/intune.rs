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
use adtwrap_intune::graph::{self, Graph, Progress, Supersedence, Win32App};
use adtwrap_intune::http::System;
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
    let app = win32_app(
        project,
        &pd.root,
        file_name,
        checked.detection_text,
        &mut warnings,
    );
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
    let token = token()?;
    let g = Graph::new(&System, token, cancel);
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
                    }
                    .to_string(),
                )
            })
            .collect(),
        architectures: match a.arch {
            adtwrap_types::Arch::X86 => "x86,x64",
            adtwrap_types::Arch::X64 => "x64",
            adtwrap_types::Arch::Arm64 => "arm64",
        }
        .into(),
        min_windows_release: a.min_windows_release,
        detection_script,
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
    #[cfg(windows)]
    #[test]
    fn long_tokens_round_trip_through_credential_manager() {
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
