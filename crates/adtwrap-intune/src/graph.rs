//! Adds a built package to Intune as a Windows app (Win32) through Microsoft Graph: the app
//! with its settings, detection script, icon and categories, the encrypted content uploaded
//! to the storage Intune hands out, the commit with the package's keys, and supersedence
//! of the previous version.
//!
//! Graph's `beta` endpoint is used, as the admin center does: detection rules and some
//! requirement settings of Win32 apps are only there.

use std::cell::RefCell;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::http::{Http, Request, Response, encode};

pub const GRAPH: &str = "https://graph.microsoft.com/beta/deviceAppManagement";

/// Where the admin center shows an app.
pub fn admin_center_url(app_id: &str) -> String {
    format!(
        "https://intune.microsoft.com/#view/Microsoft_Intune_Apps/SettingsMenu/~/0/appId/{app_id}"
    )
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Config(String),
    #[error("{0}")]
    Auth(String),
    #[error("could not reach Microsoft: {0}")]
    Network(String),
    #[error("{what} failed (HTTP {status}): {message}")]
    Graph {
        what: String,
        status: u16,
        message: String,
    },
    #[error("{0}")]
    Failed(String),
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Package(#[from] crate::Error),
    #[error(
        "Intune already has this app in this version (app {0}); a new revision of the same \
         version is refused as well: package a new version, or delete that app in Intune first"
    )]
    Duplicate(String),
    /// The app was created but not finished; it stays in Intune for the packager to look at
    /// or delete.
    #[error("{cause} The app was created in Intune but is not complete: {}", admin_center_url(.app_id))]
    Incomplete { app_id: String, cause: Box<Error> },
}

pub type Result<T> = std::result::Result<T, Error>;

/// What Intune is told about the app. The caller fills it from the project.
#[derive(Debug, Clone, PartialEq)]
pub struct Win32App {
    pub display_name: String,
    pub description: String,
    pub publisher: String,
    pub version: String,
    pub information_url: Option<String>,
    pub notes: Option<String>,
    pub categories: Vec<String>,
    pub icon_png: Option<Vec<u8>>,
    /// The `.intunewin` file's name, as Intune shows it.
    pub file_name: String,
    pub install_command: String,
    pub uninstall_command: String,
    pub run_as_system: bool,
    /// `(code, type)` with Graph's type names: `success`, `softReboot`, `hardReboot`, `retry`.
    pub return_codes: Vec<(i64, String)>,
    /// `x86,x64`, `x64` or `arm64`.
    pub architectures: String,
    /// `1607`, ...
    pub min_windows_release: String,
    pub detection_script: String,
    /// Intune's own detection rules, used in place of the script when there are any.
    pub detection_rules: Vec<NativeRule>,
    pub delivery: Delivery,
}

/// How Intune delivers the app beyond the package: requirements, dependencies, run time and
/// restart.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Delivery {
    pub max_run_minutes: Option<u32>,
    /// Graph's `deviceRestartBehavior`: `basedOnReturnCode`, `allow`, `suppress`, `force`.
    pub restart: Option<String>,
    pub min_free_disk_mb: Option<u32>,
    pub min_memory_mb: Option<u32>,
    pub min_processors: Option<u32>,
    pub min_cpu_mhz: Option<u32>,
    pub requirement_scripts: Vec<RequirementScript>,
    pub dependencies: Vec<Dependency>,
}

/// A PowerShell requirement: the device may have the app when the script writes `True`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequirementScript {
    pub name: String,
    pub script: String,
    pub run_as_32bit: bool,
}

/// An app that must be on the device first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    /// The Intune app's id.
    pub app_id: String,
    /// What the admin center calls it, for messages.
    pub label: String,
    /// Intune installs it when it is missing; otherwise it only waits for it.
    pub auto_install: bool,
    /// What the app must be called in Intune, where someone approved it by that name.
    pub name: Option<String>,
}

/// One of Intune's own detection rules. Operations and operators are Graph's names
/// (`exists`, `version`, `greaterThanOrEqual`, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeRule {
    ProductCode {
        product_code: String,
        /// The operator and version, when the version is compared.
        version: Option<(String, String)>,
    },
    Registry {
        key_path: String,
        value_name: Option<String>,
        check_32bit: bool,
        operation: String,
        operator: String,
        value: Option<String>,
    },
    File {
        path: String,
        name: String,
        check_32bit: bool,
        operation: String,
        operator: String,
        value: Option<String>,
    },
}

impl NativeRule {
    fn json(&self) -> Value {
        match self {
            Self::ProductCode {
                product_code,
                version,
            } => {
                let (op, v) = version
                    .clone()
                    .unwrap_or_else(|| ("notConfigured".into(), String::new()));
                let mut r = json!({
                    "@odata.type": "#microsoft.graph.win32LobAppProductCodeRule",
                    "ruleType": "detection",
                    "productCode": product_code,
                    "productVersionOperator": op,
                });
                if !v.is_empty() {
                    r["productVersion"] = json!(v);
                }
                r
            }
            Self::Registry {
                key_path,
                value_name,
                check_32bit,
                operation,
                operator,
                value,
            } => {
                let mut r = json!({
                    "@odata.type": "#microsoft.graph.win32LobAppRegistryRule",
                    "ruleType": "detection",
                    "check32BitOn64System": check_32bit,
                    "keyPath": key_path,
                    "operationType": operation,
                    "operator": operator,
                });
                if let Some(n) = value_name {
                    r["valueName"] = json!(n);
                }
                if let Some(v) = value {
                    r["comparisonValue"] = json!(v);
                }
                r
            }
            Self::File {
                path,
                name,
                check_32bit,
                operation,
                operator,
                value,
            } => {
                let mut r = json!({
                    "@odata.type": "#microsoft.graph.win32LobAppFileSystemRule",
                    "ruleType": "detection",
                    "check32BitOn64System": check_32bit,
                    "path": path,
                    "fileOrFolderName": name,
                    "operationType": operation,
                    "operator": operator,
                });
                if let Some(v) = value {
                    r["comparisonValue"] = json!(v);
                }
                r
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Supersedence {
    /// The new app is installed over the old one, which the package itself upgrades.
    Update,
    /// Intune uninstalls the old app first.
    Replace,
}

impl Supersedence {
    fn graph(self) -> &'static str {
        match self {
            Self::Update => "update",
            Self::Replace => "replace",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    Step(String),
    Uploaded { done: u64, total: u64 },
    Warning(String),
}

/// What was published.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub app_id: String,
    /// Whether the previous version asked for was superseded; it is not when it is gone or
    /// is not an earlier version of this app (see the warnings).
    pub superseded: bool,
    pub warnings: Vec<String>,
}

/// How many times a request is sent before its failure is one.
const ATTEMPTS: u32 = 5;

/// Asks for a new access token.
type Renew<'a> = &'a mut dyn FnMut() -> std::result::Result<String, String>;

/// Graph with an access token, renewed when it runs out if [`Graph::renewing`] says how.
pub struct Graph<'a> {
    http: &'a dyn Http,
    token: RefCell<String>,
    new_token: RefCell<Option<Renew<'a>>>,
    cancel: &'a AtomicBool,
    /// First wait between polls; doubled up to 10 s.
    pub poll: Duration,
    /// Longest wait for Intune to prepare storage or to process the upload.
    pub poll_limit: Duration,
    /// Size of each block put to storage.
    pub block: usize,
    /// Longest wait asked for by `Retry-After` before a retry.
    pub max_retry_after: Duration,
}

impl<'a> Graph<'a> {
    pub fn new(http: &'a dyn Http, token: impl Into<String>, cancel: &'a AtomicBool) -> Self {
        Self {
            http,
            token: RefCell::new(token.into()),
            new_token: RefCell::new(None),
            cancel,
            poll: Duration::from_secs(2),
            poll_limit: Duration::from_secs(30 * 60),
            block: 6 << 20,
            max_retry_after: Duration::from_secs(30),
        }
    }

    /// Asks `new_token` for another token when Graph no longer takes this one: a large
    /// upload can last longer than the hour or so a token does.
    pub fn renewing(self, new_token: Renew<'a>) -> Self {
        self.new_token.replace(Some(new_token));
        self
    }

    fn check_cancel(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Sends `r` with the token, retrying when Graph says it is busy. A POST that a
    /// gateway gave up on (502, 504) may have been carried out, so it is not sent again:
    /// that could make a second app.
    fn send(&self, what: &str, r: Request) -> Result<Response> {
        let busy: &[u16] = if r.method == "POST" {
            &[429, 503]
        } else {
            &[429, 502, 503, 504]
        };
        let mut renewed = false;
        let mut attempt = 0;
        loop {
            let with_token = r
                .clone()
                .header("Authorization", format!("Bearer {}", self.token.borrow()));
            let resp = self
                .http
                .send(with_token)
                .map_err(|e| Error::Network(format!("{what}: {e}")))?;
            // Refused before anything was done: the token ran out.
            if resp.status == 401
                && !renewed
                && let Some(ask) = self.new_token.borrow_mut().as_mut()
            {
                renewed = true;
                let token = ask().map_err(|e| Error::Failed(format!("{what}: {e}")))?;
                self.token.replace(token);
                continue;
            }
            attempt += 1;
            if busy.contains(&resp.status) && attempt < ATTEMPTS {
                self.sleep(self.retry_after(Some(&resp), attempt))?;
                continue;
            }
            return Ok(resp);
        }
    }

    /// Sends `r` to storage, again when the network or storage fails for the moment. A
    /// block or the block list put twice is the same as put once.
    fn put(&self, r: &Request) -> Result<Response> {
        let mut attempt = 0;
        loop {
            self.check_cancel()?;
            let answer = self.http.send(r.clone());
            attempt += 1;
            let wait = match &answer {
                Ok(resp) if !matches!(resp.status, 408 | 429 | 500..=599) => None,
                Ok(resp) => Some(self.retry_after(Some(resp), attempt)),
                Err(_) => Some(self.retry_after(None, attempt)),
            };
            match wait {
                Some(wait) if attempt < ATTEMPTS => self.sleep(wait)?,
                _ => return answer.map_err(|e| Error::Network(format!("uploading: {e}"))),
            }
        }
    }

    /// How long to wait before attempt `attempt` + 1: what the answer asks for, else
    /// longer each time.
    fn retry_after(&self, resp: Option<&Response>, attempt: u32) -> Duration {
        resp.and_then(|r| r.header("Retry-After"))
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map_or(Duration::from_secs(2 << attempt), Duration::from_secs)
            .min(self.max_retry_after)
    }

    fn sleep(&self, d: Duration) -> Result<()> {
        let end = Instant::now() + d;
        while Instant::now() < end {
            self.check_cancel()?;
            std::thread::sleep((end - Instant::now()).min(Duration::from_millis(200)));
        }
        self.check_cancel()
    }

    /// A Graph call whose answer must be a success; its JSON body.
    fn call(
        &self,
        what: &str,
        method: &'static str,
        url: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let mut r = Request::new(method, url);
        if let Some(b) = &body {
            r = r.json(b);
        }
        let resp = self.send(what, r)?;
        if resp.ok() {
            Ok(resp.json())
        } else {
            Err(graph_error(what, &resp))
        }
    }

    /// The Win32 app called `name` in `version`, if Intune has one.
    pub fn find_app(&self, name: &str, version: &str) -> Result<Option<String>> {
        let filter = format!("displayName eq '{}'", name.replace('\'', "''"));
        let url = format!(
            "{GRAPH}/mobileApps?$filter={}&$select=id,displayName,displayVersion",
            encode(&filter)
        );
        let j = self.call("Looking for the app in Intune", "GET", &url, None)?;
        Ok(j["value"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| a["@odata.type"].as_str() == Some("#microsoft.graph.win32LobApp"))
            .find(|a| a["displayVersion"].as_str() == Some(version))
            .and_then(|a| a["id"].as_str())
            .map(str::to_string))
    }

    /// The app `id` (its type, name and version), or `None` when Intune no longer has it.
    pub fn app(&self, id: &str) -> Result<Option<Value>> {
        let url = format!(
            "{GRAPH}/mobileApps/{}?$select=id,displayName,displayVersion",
            encode(id)
        );
        let resp = self.send("Looking for the previous version", Request::new("GET", url))?;
        match resp.status {
            404 => Ok(None),
            _ if resp.ok() => Ok(Some(resp.json())),
            _ => Err(graph_error("Looking for the previous version", &resp)),
        }
    }

    /// Adds `app` with the content of `intunewin`, superseding `supersede` when given.
    pub fn publish(
        &self,
        app: &Win32App,
        intunewin: &Path,
        supersede: Option<(&str, Supersedence)>,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Published> {
        let meta = crate::read_metadata(intunewin)?;
        let mut warnings = Vec::new();

        progress(Progress::Step("Checking Intune for this version".into()));
        if let Some(id) = self.find_app(&app.display_name, &app.version)? {
            return Err(Error::Duplicate(id));
        }
        // The id comes from a file on the share that anyone packaging there can edit, and
        // Replace uninstalls the app it names: it must be an earlier version of this app.
        let supersede = match supersede {
            Some((old, kind)) => match supersede_problem(self.app(old)?.as_ref(), old, app) {
                None => Some((old, kind)),
                Some(why) => {
                    warn(
                        progress,
                        &mut warnings,
                        format!("{why}; this version supersedes nothing."),
                    );
                    None
                }
            },
            None => None,
        };
        // Checked before anything is made: a dependency Intune does not have would leave
        // an app that can never install.
        for d in &app.delivery.dependencies {
            progress(Progress::Step(format!(
                "Checking the dependency {}",
                d.label
            )));
            let found = self.app(&d.app_id)?;
            let win32 = found.as_ref().is_some_and(|f| {
                f["@odata.type"]
                    .as_str()
                    .is_none_or(|t| t == "#microsoft.graph.win32LobApp")
            });
            if !win32 {
                return Err(Error::Failed(format!(
                    "The dependency {} (app {}) is not a Windows app (Win32) in Intune; publish it first, or correct it under Intune delivery",
                    d.label, d.app_id
                )));
            }
            let called = found
                .as_ref()
                .and_then(|f| f["displayName"].as_str())
                .unwrap_or_default();
            if let Some(name) = &d.name
                && !name.trim().eq_ignore_ascii_case(called.trim())
            {
                return Err(Error::Failed(format!(
                    "The dependency {} (app {}) is \"{called}\" in Intune, not \"{name}\" as approved",
                    d.label, d.app_id
                )));
            }
        }
        self.check_cancel()?;

        progress(Progress::Step("Creating the app".into()));
        let created = self.call(
            "Creating the app",
            "POST",
            &format!("{GRAPH}/mobileApps"),
            Some(app_body(app, &meta.setup_file)),
        )?;
        let app_id = created["id"]
            .as_str()
            .ok_or_else(|| Error::Failed("Intune gave the new app no id".into()))?
            .to_string();

        let superseded = supersede.is_some();
        let rest = self.finish(
            app,
            intunewin,
            &meta,
            &app_id,
            supersede,
            progress,
            &mut warnings,
        );
        match rest {
            Ok(()) => Ok(Published {
                app_id,
                superseded,
                warnings,
            }),
            Err(cause) => Err(Error::Incomplete {
                app_id,
                cause: Box::new(cause),
            }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        &self,
        app: &Win32App,
        intunewin: &Path,
        meta: &crate::Metadata,
        app_id: &str,
        supersede: Option<(&str, Supersedence)>,
        progress: &mut dyn FnMut(Progress),
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        let app_url = format!("{GRAPH}/mobileApps/{app_id}");
        if !app.categories.is_empty() {
            progress(Progress::Step("Setting the categories".into()));
            let all = self.call(
                "Reading the app categories",
                "GET",
                &format!("{GRAPH}/mobileAppCategories?$select=id,displayName"),
                None,
            )?;
            for name in &app.categories {
                let found = all["value"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|c| {
                        c["displayName"]
                            .as_str()
                            .is_some_and(|d| d.eq_ignore_ascii_case(name.trim()))
                    })
                    .and_then(|c| c["id"].as_str());
                match found {
                    Some(id) => {
                        self.call(
                            "Setting a category",
                            "POST",
                            &format!("{app_url}/categories/$ref"),
                            Some(
                                json!({ "@odata.id": format!("{GRAPH}/mobileAppCategories/{id}") }),
                            ),
                        )?;
                    }
                    None => warn(
                        progress,
                        warnings,
                        format!("Intune has no app category \"{name}\"; it was left out."),
                    ),
                }
            }
        }
        self.check_cancel()?;

        progress(Progress::Step("Preparing the upload".into()));
        let lob = format!("{app_url}/microsoft.graph.win32LobApp");
        let version = self.call(
            "Creating a content version",
            "POST",
            &format!("{lob}/contentVersions"),
            Some(json!({})),
        )?;
        let version_id = id_of(&version, "content version")?;
        let files_url = format!("{lob}/contentVersions/{version_id}/files");
        let file = self.call(
            "Creating the content file",
            "POST",
            &files_url,
            Some(json!({
                "@odata.type": "#microsoft.graph.mobileAppContentFile",
                "name": app.file_name,
                "size": meta.unencrypted_size,
                "sizeEncrypted": meta.encrypted_size,
                "manifest": null,
                "isDependency": false,
            })),
        )?;
        let file_url = format!("{files_url}/{}", id_of(&file, "content file")?);
        let ready = self.wait_for(&file_url, "azureStorageUriRequest", "Preparing the storage")?;
        let mut sas = storage_uri(&ready)?;

        progress(Progress::Step("Uploading the content".into()));
        let (size, mut content) = crate::open_content(intunewin)?;
        let mut ids = Vec::new();
        let mut done = 0u64;
        let mut buf = vec![0u8; self.block];
        loop {
            self.check_cancel()?;
            let n = read_full(&mut content, &mut buf)
                .map_err(|e| Error::Failed(format!("reading {}: {e}", intunewin.display())))?;
            if n == 0 {
                break;
            }
            let id = crate::base64(format!("block-{:08}", ids.len()).as_bytes());
            let put = |sas: &str| {
                self.put(
                    &Request::new("PUT", format!("{sas}&comp=block&blockid={}", encode(&id)))
                        .header("x-ms-blob-type", "BlockBlob")
                        .bytes(buf[..n].to_vec()),
                )
            };
            let mut resp = put(&sas)?;
            if resp.status == 403 {
                // The storage address expires after a while; Intune hands out a new one.
                sas = self.renew(&file_url)?;
                resp = put(&sas)?;
            }
            if !resp.ok() {
                return Err(storage_error("Uploading the content", &resp));
            }
            ids.push(id);
            done += n as u64;
            progress(Progress::Uploaded { done, total: size });
        }
        let list: String = ids
            .iter()
            .map(|i| format!("<Latest>{i}</Latest>"))
            .collect();
        let finish = |sas: &str| {
            self.put(
                &Request::new("PUT", format!("{sas}&comp=blocklist"))
                    .header("Content-Type", "application/xml")
                    .bytes(
                        format!(
                            "<?xml version=\"1.0\" encoding=\"utf-8\"?><BlockList>{list}</BlockList>"
                        )
                        .into_bytes(),
                    ),
            )
        };
        let mut resp = finish(&sas)?;
        if resp.status == 403 {
            sas = self.renew(&file_url)?;
            resp = finish(&sas)?;
        }
        if !resp.ok() {
            return Err(storage_error("Finishing the upload", &resp));
        }

        progress(Progress::Step("Committing the content".into()));
        let e = &meta.encryption;
        self.call(
            "Committing the content",
            "POST",
            &format!("{file_url}/commit"),
            Some(json!({
                "fileEncryptionInfo": {
                    "@odata.type": "microsoft.graph.fileEncryptionInfo",
                    "encryptionKey": crate::base64(&e.key),
                    "macKey": crate::base64(&e.mac_key),
                    "initializationVector": crate::base64(&e.iv),
                    "mac": crate::base64(&e.mac),
                    "profileIdentifier": "ProfileVersion1",
                    "fileDigest": crate::base64(&e.digest),
                    "fileDigestAlgorithm": "SHA256",
                }
            })),
        )?;
        self.wait_for(&file_url, "commitFile", "Intune processing the content")?;
        self.call(
            "Setting the committed content",
            "PATCH",
            &app_url,
            Some(json!({
                "@odata.type": "#microsoft.graph.win32LobApp",
                "committedContentVersion": version_id,
            })),
        )?;

        // One call with every relationship: it sets the app's relationships as a whole.
        let relationships = relationships(supersede, &app.delivery.dependencies);
        if !relationships.is_empty() {
            let what = match (supersede.is_some(), app.delivery.dependencies.is_empty()) {
                (true, true) => "Superseding the previous version",
                (false, _) => "Setting the dependencies",
                (true, false) => "Superseding the previous version and setting the dependencies",
            };
            progress(Progress::Step(what.into()));
            self.call(
                what,
                "POST",
                &format!("{app_url}/updateRelationships"),
                Some(json!({ "relationships": relationships })),
            )?;
        }
        Ok(())
    }

    /// Polls the content file until its `uploadState` is `<stage>Success`.
    fn wait_for(&self, file_url: &str, stage: &str, what: &str) -> Result<Value> {
        let end = Instant::now() + self.poll_limit;
        let mut wait = self.poll;
        loop {
            let f = self.call(what, "GET", file_url, None)?;
            let state = f["uploadState"].as_str().unwrap_or_default();
            if state == format!("{stage}Success") {
                return Ok(f);
            }
            if state.ends_with("Failed") || state.ends_with("TimedOut") {
                return Err(Error::Failed(format!("{what}: Intune reported {state}")));
            }
            if Instant::now() >= end {
                return Err(Error::Failed(format!(
                    "{what}: Intune did not finish in {} minutes (state {state})",
                    self.poll_limit.as_secs() / 60
                )));
            }
            self.sleep(wait)?;
            wait = (wait * 2).min(Duration::from_secs(10)).max(self.poll);
        }
    }

    fn renew(&self, file_url: &str) -> Result<String> {
        self.call(
            "Renewing the upload",
            "POST",
            &format!("{file_url}/renewUpload"),
            Some(json!({})),
        )?;
        let f = self.wait_for(file_url, "azureStorageUriRenewal", "Renewing the upload")?;
        storage_uri(&f)
    }
}

/// Why the Intune app `found` (asked for as `id`) may not be superseded by `app`, if it may
/// not: it must be a Win32 app of the same name in an earlier version. A later one, pointed
/// to by a changed `published.json`, would be uninstalled by Replace.
fn supersede_problem(found: Option<&Value>, id: &str, app: &Win32App) -> Option<String> {
    let Some(f) = found else {
        return Some(format!(
            "The previous version (app {id}) is no longer in Intune"
        ));
    };
    let name = f["displayName"].as_str().unwrap_or_default();
    let version = f["displayVersion"].as_str().unwrap_or_default();
    let win32 = f["@odata.type"]
        .as_str()
        .is_none_or(|t| t == "#microsoft.graph.win32LobApp");
    if !win32 || !name.trim().eq_ignore_ascii_case(app.display_name.trim()) {
        Some(format!(
            "The app recorded as the previous version (app {id}, \"{name}\") is not {}",
            app.display_name
        ))
    } else if version == app.version {
        Some(format!(
            "The app recorded as the previous version (app {id}) has this same version"
        ))
    } else if version.trim().is_empty()
        || adtwrap_types::version::compare(version, &app.version) != std::cmp::Ordering::Less
    {
        Some(format!(
            "The app recorded as the previous version (app {id}, version \"{version}\") is not \
             earlier than {}",
            app.version
        ))
    } else {
        None
    }
}

/// Tells `progress` about `w` and keeps it for the outcome.
fn warn(progress: &mut dyn FnMut(Progress), warnings: &mut Vec<String>, w: String) {
    progress(Progress::Warning(w.clone()));
    warnings.push(w);
}

/// The body that creates the app.
pub fn app_body(app: &Win32App, setup_file: &str) -> Value {
    let mut b = json!({
        "@odata.type": "#microsoft.graph.win32LobApp",
        "displayName": app.display_name,
        "description": app.description,
        "publisher": app.publisher,
        "displayVersion": app.version,
        "isFeatured": false,
        "fileName": app.file_name,
        "setupFilePath": setup_file,
        "installCommandLine": app.install_command,
        "uninstallCommandLine": app.uninstall_command,
        "applicableArchitectures": app.architectures,
        "minimumSupportedWindowsRelease": app.min_windows_release,
        "installExperience": {
            "@odata.type": "microsoft.graph.win32LobAppInstallExperience",
            "runAsAccount": if app.run_as_system { "system" } else { "user" },
            "deviceRestartBehavior": app.delivery.restart.as_deref().unwrap_or("basedOnReturnCode"),
        },
        "returnCodes": app.return_codes.iter().map(|(c, t)| json!({
            "@odata.type": "#microsoft.graph.win32LobAppReturnCode",
            "returnCode": c,
            "type": t,
        })).collect::<Vec<_>>(),
        "rules": rules(app),
    });
    let d = &app.delivery;
    if let Some(m) = d.max_run_minutes {
        b["installExperience"]["maxRunTimeInMinutes"] = json!(m);
    }
    for (key, value) in [
        ("minimumFreeDiskSpaceInMB", d.min_free_disk_mb),
        ("minimumMemoryInMB", d.min_memory_mb),
        ("minimumNumberOfProcessors", d.min_processors),
        ("minimumCpuSpeedInMHz", d.min_cpu_mhz),
    ] {
        if let Some(v) = value {
            b[key] = json!(v);
        }
    }
    if let Some(u) = &app.information_url {
        b["informationUrl"] = json!(u);
    }
    if let Some(n) = &app.notes {
        b["notes"] = json!(n);
    }
    if let Some(png) = &app.icon_png {
        b["largeIcon"] = json!({
            "@odata.type": "#microsoft.graph.mimeContent",
            "type": "image/png",
            "value": crate::base64(png),
        });
    }
    b
}

/// The detection rules (Intune's own when there are any, else the script) and the
/// requirement scripts.
fn rules(app: &Win32App) -> Vec<Value> {
    let mut out: Vec<Value> = if app.detection_rules.is_empty() {
        vec![json!({
            "@odata.type": "#microsoft.graph.win32LobAppPowerShellScriptRule",
            "ruleType": "detection",
            "enforceSignatureCheck": false,
            "runAs32Bit": false,
            "scriptContent": crate::base64(app.detection_script.as_bytes()),
            "operationType": "notConfigured",
            "operator": "notConfigured",
        })]
    } else {
        app.detection_rules.iter().map(NativeRule::json).collect()
    };
    out.extend(app.delivery.requirement_scripts.iter().map(|r| {
        json!({
            "@odata.type": "#microsoft.graph.win32LobAppPowerShellScriptRule",
            "ruleType": "requirement",
            "displayName": r.name,
            "enforceSignatureCheck": false,
            "runAs32Bit": r.run_as_32bit,
            "runAsAccount": "system",
            "scriptContent": crate::base64(r.script.as_bytes()),
            "operationType": "boolean",
            "operator": "equal",
            "comparisonValue": "True",
        })
    }));
    out
}

/// The app's relationships: the version it supersedes and the apps it depends on.
fn relationships(supersede: Option<(&str, Supersedence)>, deps: &[Dependency]) -> Vec<Value> {
    let mut out: Vec<Value> = supersede
        .map(|(old, kind)| {
            json!({
                "@odata.type": "#microsoft.graph.mobileAppSupersedence",
                "targetId": old,
                "supersedenceType": kind.graph(),
            })
        })
        .into_iter()
        .collect();
    out.extend(deps.iter().map(|d| {
        json!({
            "@odata.type": "#microsoft.graph.mobileAppDependency",
            "targetId": d.app_id,
            "dependencyType": if d.auto_install { "autoInstall" } else { "detect" },
        })
    }));
    out
}

fn id_of(v: &Value, what: &str) -> Result<String> {
    v["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| Error::Failed(format!("Intune gave the {what} no id")))
}

/// The upload address of a content file, checked to be Azure Blob Storage over https: the
/// content goes to whatever host this names.
fn storage_uri(file: &Value) -> Result<String> {
    let uri = file["azureStorageUri"]
        .as_str()
        .ok_or_else(|| Error::Failed("Intune gave no storage address".into()))?;
    check_storage_uri(uri)?;
    Ok(uri.to_string())
}

pub fn check_storage_uri(uri: &str) -> Result<()> {
    let ok = uri
        .strip_prefix("https://")
        .and_then(|rest| {
            let (host, tail) = rest.split_once('/')?;
            Some(
                host.ends_with(".blob.core.windows.net")
                    && host[..host.len() - ".blob.core.windows.net".len()]
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric())
                    && tail.contains('?'),
            )
        })
        .unwrap_or(false);
    if ok {
        Ok(())
    } else {
        Err(Error::Failed(
            "Intune gave a storage address that is not Azure Blob Storage; nothing was uploaded"
                .into(),
        ))
    }
}

fn graph_error(what: &str, r: &Response) -> Error {
    let j = r.json();
    let message = j["error"]["message"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| String::from_utf8_lossy(&r.body).into_owned());
    let hint = match r.status {
        401 => " Sign in again.",
        403 => {
            " The signed-in account or the app registration lacks DeviceManagementApps.ReadWrite.All, \
             or an Intune role that may add apps."
        }
        _ => "",
    };
    Error::Graph {
        what: what.into(),
        status: r.status,
        message: format!("{}{hint}", shorten(&crate::http::redact(&message))),
    }
}

fn storage_error(what: &str, r: &Response) -> Error {
    // Storage answers in XML; its code is enough and its text may echo the signature.
    let body = String::from_utf8_lossy(&r.body);
    let code = body
        .split("<Code>")
        .nth(1)
        .and_then(|s| s.split('<').next())
        .unwrap_or("no details");
    Error::Graph {
        what: what.into(),
        status: r.status,
        message: code.to_string(),
    }
}

fn shorten(s: &str) -> String {
    let s = s.trim();
    match s.char_indices().nth(400) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

fn read_full(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Answers requests in the order the test expects them, and records them.
    struct Script {
        steps: Mutex<Vec<(&'static str, &'static str, Response)>>,
        seen: Mutex<Vec<Request>>,
    }

    fn resp(status: u16, body: Value) -> Response {
        Response {
            status,
            headers: Vec::new(),
            body: serde_json::to_vec(&body).unwrap(),
        }
    }

    impl Script {
        fn new(steps: Vec<(&'static str, &'static str, Response)>) -> Self {
            Self {
                steps: Mutex::new(steps.into_iter().rev().collect()),
                seen: Mutex::new(Vec::new()),
            }
        }
        fn done(&self) -> Vec<Request> {
            assert!(
                self.steps.lock().unwrap().is_empty(),
                "requests not made: {:?}",
                self.steps
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|s| (s.0, s.1))
                    .collect::<Vec<_>>()
            );
            self.seen.lock().unwrap().clone()
        }
    }

    impl Http for Script {
        fn send(&self, r: Request) -> std::io::Result<Response> {
            let (method, part, answer) = self
                .steps
                .lock()
                .unwrap()
                .pop()
                .unwrap_or_else(|| panic!("unexpected {} {}", r.method, r.url));
            assert_eq!(r.method, method, "{}", r.url);
            assert!(r.url.contains(part), "{} should contain {part}", r.url);
            self.seen.lock().unwrap().push(r);
            // Status 0 stands for a network that failed.
            if answer.status == 0 {
                return Err(std::io::ErrorKind::ConnectionReset.into());
            }
            Ok(answer)
        }
    }

    fn app() -> Win32App {
        Win32App {
            display_name: "Igor Pavlov 7-Zip".into(),
            description: "Igor Pavlov 7-Zip 25.01".into(),
            publisher: "Igor Pavlov".into(),
            version: "25.01".into(),
            information_url: Some("https://www.7-zip.org".into()),
            notes: None,
            categories: vec!["Utilities".into(), "Missing".into()],
            icon_png: Some(b"\x89PNG".to_vec()),
            file_name: "7-Zip.intunewin".into(),
            install_command: "Invoke-AppDeployToolkit.exe -DeploymentType Install".into(),
            uninstall_command: "Invoke-AppDeployToolkit.exe -DeploymentType Uninstall".into(),
            run_as_system: true,
            return_codes: vec![(0, "success".into()), (3010, "softReboot".into())],
            architectures: "x64".into(),
            min_windows_release: "1607".into(),
            detection_script: "exit 0".into(),
            detection_rules: Vec::new(),
            delivery: Delivery::default(),
        }
    }

    fn package(dir: &Path) -> std::path::PathBuf {
        let src = dir.join("PSADT");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("Invoke-AppDeployToolkit.exe"), b"MZ").unwrap();
        // Random bytes do not compress, so the content spans several small blocks.
        let mut noise = vec![0u8; 50_000];
        getrandom::fill(&mut noise).unwrap();
        std::fs::write(src.join("noise.bin"), noise).unwrap();
        let out = dir.join("7-Zip.intunewin");
        crate::pack(&src, "Invoke-AppDeployToolkit.exe", &out).unwrap();
        out
    }

    const SAS: &str = "https://mmpc.blob.core.windows.net/c/f?sv=2024&sig=SECRET";

    fn quick<'a>(http: &'a Script, cancel: &'a AtomicBool) -> Graph<'a> {
        let mut g = Graph::new(http, "TOKEN", cancel);
        g.poll = Duration::ZERO;
        g.block = 20_000;
        g
    }

    #[test]
    fn a_package_is_published_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        let file = package(tmp.path());
        let blocks = crate::read_metadata(&file)
            .unwrap()
            .encrypted_size
            .div_ceil(20_000);
        let mut steps = vec![
            (
                "GET",
                "/mobileApps?$filter=displayName%20eq%20%27Igor%20Pavlov%207-Zip%27",
                resp(
                    200,
                    json!({"value": [
                        {"@odata.type": "#microsoft.graph.win32LobApp", "id": "old", "displayVersion": "24.09"}
                    ]}),
                ),
            ),
            (
                "GET",
                "/mobileApps/old?$select=id,displayName,displayVersion",
                resp(
                    200,
                    json!({"@odata.type": "#microsoft.graph.win32LobApp", "id": "old",
                        "displayName": "Igor Pavlov 7-Zip", "displayVersion": "24.09"}),
                ),
            ),
            ("POST", "/mobileApps", resp(201, json!({"id": "new"}))),
            (
                "GET",
                "/mobileAppCategories",
                resp(
                    200,
                    json!({"value": [{"id": "c1", "displayName": "utilities"}]}),
                ),
            ),
            (
                "POST",
                "/mobileApps/new/categories/$ref",
                resp(204, json!(null)),
            ),
            (
                "POST",
                "/mobileApps/new/microsoft.graph.win32LobApp/contentVersions",
                resp(201, json!({"id": "1"})),
            ),
            (
                "POST",
                "/contentVersions/1/files",
                resp(201, json!({"id": "f"})),
            ),
            (
                "GET",
                "/contentVersions/1/files/f",
                resp(200, json!({"uploadState": "azureStorageUriRequestPending"})),
            ),
            (
                "GET",
                "/contentVersions/1/files/f",
                resp(
                    200,
                    json!({"uploadState": "azureStorageUriRequestSuccess", "azureStorageUri": SAS}),
                ),
            ),
        ];
        // The first block meets an expired address and is put again after a renewal.
        steps.push(("PUT", "&comp=block&blockid=", resp(403, json!(null))));
        steps.push(("POST", "/files/f/renewUpload", resp(204, json!(null))));
        steps.push((
            "GET",
            "/files/f",
            resp(
                200,
                json!({"uploadState": "azureStorageUriRenewalSuccess", "azureStorageUri": SAS}),
            ),
        ));
        for _ in 0..blocks {
            steps.push(("PUT", "&comp=block&blockid=", resp(201, json!(null))));
        }
        steps.extend([
            ("PUT", "&comp=blocklist", resp(201, json!(null))),
            ("POST", "/files/f/commit", resp(200, json!(null))),
            (
                "GET",
                "/files/f",
                resp(200, json!({"uploadState": "commitFilePending"})),
            ),
            (
                "GET",
                "/files/f",
                resp(200, json!({"uploadState": "commitFileSuccess"})),
            ),
            ("PATCH", "/mobileApps/new", resp(204, json!(null))),
            (
                "POST",
                "/mobileApps/new/updateRelationships",
                resp(200, json!(null)),
            ),
        ]);
        let http = Script::new(steps);
        let cancel = AtomicBool::new(false);
        let mut seen_progress = Vec::new();
        let out = quick(&http, &cancel)
            .publish(
                &app(),
                &file,
                Some(("old", Supersedence::Update)),
                &mut |p| seen_progress.push(p),
            )
            .unwrap();
        assert_eq!(out.app_id, "new");
        assert_eq!(out.warnings.len(), 1);
        assert!(out.warnings[0].contains("\"Missing\""));
        let reqs = http.done();
        assert!(reqs.iter().all(|r| {
            r.url.contains("blob.core.windows.net")
                || r.headers
                    .contains(&("Authorization".into(), "Bearer TOKEN".into()))
        }));
        // The token never goes to storage.
        assert!(
            reqs.iter()
                .filter(|r| r.url.contains("blob.core.windows.net"))
                .all(|r| !r.headers.iter().any(|(k, _)| k == "Authorization"))
        );
        let body = |part: &str| -> Value {
            let r = reqs.iter().find(|r| r.url.ends_with(part)).unwrap();
            serde_json::from_slice(&r.body).unwrap()
        };
        let created = body("/mobileApps");
        assert_eq!(created["setupFilePath"], "Invoke-AppDeployToolkit.exe");
        assert_eq!(created["installExperience"]["runAsAccount"], "system");
        assert_eq!(created["returnCodes"][1]["type"], "softReboot");
        assert_eq!(
            created["rules"][0]["scriptContent"],
            crate::base64(b"exit 0")
        );
        assert_eq!(created["largeIcon"]["type"], "image/png");
        let meta = crate::read_metadata(&file).unwrap();
        let file_body = body("/contentVersions/1/files");
        assert_eq!(file_body["size"], meta.unencrypted_size);
        assert_eq!(file_body["sizeEncrypted"], meta.encrypted_size);
        let commit = body("/files/f/commit");
        assert_eq!(
            commit["fileEncryptionInfo"]["mac"],
            crate::base64(&meta.encryption.mac)
        );
        assert_eq!(body("/mobileApps/new")["committedContentVersion"], "1");
        assert_eq!(
            body("/updateRelationships")["relationships"][0]["supersedenceType"],
            "update"
        );
        // Every byte went up once, in order, after the renewal.
        let uploaded: Vec<u8> = reqs
            .iter()
            .filter(|r| r.url.contains("&comp=block&"))
            .skip(1)
            .flat_map(|r| r.body.clone())
            .collect();
        let (_, mut content) = crate::open_content(&file).unwrap();
        let mut expected = Vec::new();
        content.read_to_end(&mut expected).unwrap();
        assert_eq!(uploaded, expected);
        let list = String::from_utf8(
            reqs.iter()
                .find(|r| r.url.ends_with("&comp=blocklist"))
                .unwrap()
                .body
                .clone(),
        )
        .unwrap();
        assert_eq!(list.matches("<Latest>").count() as u64, blocks);
        assert!(
            matches!(seen_progress.last(), Some(Progress::Step(s)) if s.contains("Superseding"))
        );
    }

    #[test]
    fn the_same_version_is_refused_before_anything_is_created() {
        let tmp = tempfile::tempdir().unwrap();
        let file = package(tmp.path());
        let http = Script::new(vec![(
            "GET",
            "/mobileApps?$filter=",
            resp(
                200,
                json!({"value": [
                    {"@odata.type": "#microsoft.graph.win32LobApp", "id": "dup", "displayVersion": "25.01"}
                ]}),
            ),
        )]);
        let cancel = AtomicBool::new(false);
        let e = quick(&http, &cancel)
            .publish(&app(), &file, None, &mut |_| {})
            .unwrap_err();
        assert!(matches!(e, Error::Duplicate(ref id) if id == "dup"), "{e}");
        http.done();
    }

    #[test]
    fn a_failed_commit_leaves_the_app_named() {
        let tmp = tempfile::tempdir().unwrap();
        let file = package(tmp.path());
        let mut a = app();
        a.categories.clear();
        let blocks = crate::read_metadata(&file)
            .unwrap()
            .encrypted_size
            .div_ceil(20_000);
        let mut steps = vec![
            (
                "GET",
                "/mobileApps?$filter=",
                resp(200, json!({"value": []})),
            ),
            ("POST", "/mobileApps", resp(201, json!({"id": "new"}))),
            ("POST", "/contentVersions", resp(201, json!({"id": "1"}))),
            ("POST", "/files", resp(201, json!({"id": "f"}))),
            (
                "GET",
                "/files/f",
                resp(
                    200,
                    json!({"uploadState": "azureStorageUriRequestSuccess", "azureStorageUri": SAS}),
                ),
            ),
        ];
        for _ in 0..blocks {
            steps.push(("PUT", "&comp=block&", resp(201, json!(null))));
        }
        steps.extend([
            ("PUT", "&comp=blocklist", resp(201, json!(null))),
            ("POST", "/commit", resp(200, json!(null))),
            (
                "GET",
                "/files/f",
                resp(200, json!({"uploadState": "commitFileFailed"})),
            ),
        ]);
        let http = Script::new(steps);
        let cancel = AtomicBool::new(false);
        let e = quick(&http, &cancel)
            .publish(&a, &file, None, &mut |_| {})
            .unwrap_err();
        let text = e.to_string();
        assert!(matches!(e, Error::Incomplete { ref app_id, .. } if app_id == "new"));
        assert!(
            text.contains("commitFileFailed") && text.contains("appId/new"),
            "{text}"
        );
        assert!(!text.contains("SECRET"));
        http.done();
    }

    #[test]
    fn graph_errors_explain_missing_rights_and_hide_signatures() {
        let r = resp(
            403,
            json!({"error": {"message": "Forbidden at https://x/y?sig=SECRET now"}}),
        );
        let t = graph_error("Creating the app", &r).to_string();
        assert!(t.contains("HTTP 403") && t.contains("DeviceManagementApps.ReadWrite.All"));
        assert!(!t.contains("SECRET"));
    }

    #[test]
    fn only_blob_storage_is_uploaded_to() {
        check_storage_uri(SAS).unwrap();
        for bad in [
            "http://mmpc.blob.core.windows.net/c/f?sig=x",
            "https://evil.example/c/f?sig=x",
            "https://mmpc.blob.core.windows.net.evil.example/c?sig=x",
            "https://a.b.blob.core.windows.net/c?sig=x",
            "https://mmpc.blob.core.windows.net/c/f",
        ] {
            assert!(check_storage_uri(bad).is_err(), "{bad}");
        }
    }

    /// A network that fails for a moment, a busy storage and a token that ran out do not
    /// stop an upload; a POST a gateway gave up on is not sent twice.
    #[test]
    fn an_upload_survives_a_hiccup() {
        let again = |status: u16| {
            let mut r = resp(status, json!(null));
            r.headers.push(("Retry-After".into(), "0".into()));
            r
        };
        let http = Script::new(vec![
            ("PUT", "&comp=block", again(0)),
            ("PUT", "&comp=block", again(503)),
            ("PUT", "&comp=block", resp(201, json!(null))),
            ("POST", "/commit", again(401)),
            ("POST", "/commit", resp(200, json!(null))),
            ("POST", "/mobileApps", again(504)),
        ]);
        let cancel = AtomicBool::new(false);
        let mut renew = || Ok("SECOND".to_string());
        let mut g = quick(&http, &cancel).renewing(&mut renew);
        g.max_retry_after = Duration::ZERO;
        assert!(
            g.put(&Request::new("PUT", format!("{SAS}&comp=block")))
                .unwrap()
                .ok()
        );
        g.call("Committing", "POST", "https://g/commit", None)
            .unwrap();
        assert!(
            g.call("Creating", "POST", "https://g/mobileApps", None)
                .is_err()
        );
        let seen = http.done();
        let token = |i: usize| seen[i].headers.last().unwrap().1.clone();
        assert_eq!(
            (token(3), token(4)),
            ("Bearer TOKEN".into(), "Bearer SECOND".into())
        );
    }

    #[test]
    fn busy_answers_are_retried() {
        let mut busy = resp(429, json!(null));
        busy.headers.push(("Retry-After".into(), "0".into()));
        let http = Script::new(vec![
            ("GET", "/mobileApps/x", busy),
            ("GET", "/mobileApps/x", resp(404, json!(null))),
        ]);
        let cancel = AtomicBool::new(false);
        assert!(quick(&http, &cancel).app("x").unwrap().is_none());
        http.done();
    }

    #[test]
    fn only_an_earlier_version_of_the_same_app_is_superseded() {
        let a = app();
        let found = |name: &str, version: &str, ty: &str| json!({"@odata.type": ty, "displayName": name, "displayVersion": version});
        let w32 = "#microsoft.graph.win32LobApp";
        assert_eq!(
            supersede_problem(Some(&found("igor pavlov 7-zip", "24.09", w32)), "x", &a),
            None
        );
        for (f, why) in [
            (None, "no longer in Intune"),
            (
                Some(found("Contoso EDR Agent", "24.09", w32)),
                "is not Igor Pavlov 7-Zip",
            ),
            (
                Some(found(
                    "Igor Pavlov 7-Zip",
                    "24.09",
                    "#microsoft.graph.winGetApp",
                )),
                "is not",
            ),
            (
                Some(found("Igor Pavlov 7-Zip", "25.01", w32)),
                "same version",
            ),
            // Newer, also where text order says otherwise, and one that says nothing.
            (
                Some(found("Igor Pavlov 7-Zip", "26.00", w32)),
                "not earlier than 25.01",
            ),
            (
                Some(found("Igor Pavlov 7-Zip", "100.0", w32)),
                "not earlier than 25.01",
            ),
            (
                Some(found("Igor Pavlov 7-Zip", "", w32)),
                "not earlier than 25.01",
            ),
        ] {
            let p = supersede_problem(f.as_ref(), "x", &a).unwrap();
            assert!(p.contains(why), "{p}");
        }
    }

    /// Requirements, run time, restart, Intune's own detection rules and the requirement
    /// scripts are in the body as Graph names them.
    #[test]
    fn delivery_settings_are_in_the_body() {
        let mut a = app();
        let body = app_body(&a, "Invoke-AppDeployToolkit.exe");
        assert_eq!(
            body["installExperience"]["deviceRestartBehavior"],
            "basedOnReturnCode"
        );
        assert!(
            body["installExperience"]
                .get("maxRunTimeInMinutes")
                .is_none()
        );
        assert!(body.get("minimumFreeDiskSpaceInMB").is_none());
        assert_eq!(body["rules"].as_array().unwrap().len(), 1);
        assert_eq!(
            body["rules"][0]["@odata.type"],
            "#microsoft.graph.win32LobAppPowerShellScriptRule"
        );

        a.delivery = Delivery {
            max_run_minutes: Some(120),
            restart: Some("suppress".into()),
            min_free_disk_mb: Some(2048),
            min_memory_mb: Some(4096),
            min_processors: Some(2),
            min_cpu_mhz: None,
            requirement_scripts: vec![RequirementScript {
                name: "Not on AVD".into(),
                script: "$true".into(),
                run_as_32bit: false,
            }],
            dependencies: Vec::new(),
        };
        a.detection_rules = vec![
            NativeRule::ProductCode {
                product_code: "{23170F69-40C1-2702-2501-000001000000}".into(),
                version: Some(("greaterThanOrEqual".into(), "25.01".into())),
            },
            NativeRule::Registry {
                key_path: r"HKEY_LOCAL_MACHINE\SOFTWARE\7-Zip".into(),
                value_name: Some("Path".into()),
                check_32bit: false,
                operation: "exists".into(),
                operator: "notConfigured".into(),
                value: None,
            },
        ];
        let body = app_body(&a, "Invoke-AppDeployToolkit.exe");
        assert_eq!(body["installExperience"]["maxRunTimeInMinutes"], 120);
        assert_eq!(
            body["installExperience"]["deviceRestartBehavior"],
            "suppress"
        );
        assert_eq!(body["minimumFreeDiskSpaceInMB"], 2048);
        assert_eq!(body["minimumMemoryInMB"], 4096);
        assert_eq!(body["minimumNumberOfProcessors"], 2);
        assert!(body.get("minimumCpuSpeedInMHz").is_none());
        let rules = body["rules"].as_array().unwrap();
        assert_eq!(rules.len(), 3);
        assert_eq!(
            rules[0]["@odata.type"],
            "#microsoft.graph.win32LobAppProductCodeRule"
        );
        assert_eq!(rules[0]["productVersionOperator"], "greaterThanOrEqual");
        assert_eq!(
            rules[1]["@odata.type"],
            "#microsoft.graph.win32LobAppRegistryRule"
        );
        assert_eq!(rules[1]["ruleType"], "detection");
        assert!(rules[1].get("comparisonValue").is_none());
        assert_eq!(rules[2]["ruleType"], "requirement");
        assert_eq!(rules[2]["displayName"], "Not on AVD");
        assert_eq!(rules[2]["operationType"], "boolean");
        assert_eq!(rules[2]["comparisonValue"], "True");
    }

    /// Supersedence and dependencies go in one set of relationships.
    #[test]
    fn supersedence_and_dependencies_are_one_set() {
        let deps = vec![
            Dependency {
                app_id: "dep-1".into(),
                label: "Microsoft\\VC++".into(),
                auto_install: true,
                name: None,
            },
            Dependency {
                app_id: "dep-2".into(),
                label: "x".into(),
                auto_install: false,
                name: None,
            },
        ];
        let r = relationships(Some(("old", Supersedence::Replace)), &deps);
        assert_eq!(r.len(), 3);
        assert_eq!(r[0]["supersedenceType"], "replace");
        assert_eq!(r[1]["@odata.type"], "#microsoft.graph.mobileAppDependency");
        assert_eq!(r[1]["dependencyType"], "autoInstall");
        assert_eq!(r[2]["dependencyType"], "detect");
        assert!(relationships(None, &[]).is_empty());
    }

    /// An app id says nothing to whoever approves: the app must be called what they saw, and
    /// it is checked before anything is made. The script refuses requests it does not expect.
    #[test]
    fn a_dependency_with_another_name_than_approved_stops_the_publish() {
        let tmp = tempfile::tempdir().unwrap();
        let file = package(tmp.path());
        let publish = |approved: Option<&str>, called: &str, goes_on: bool| {
            let mut a = app();
            a.delivery.dependencies.push(Dependency {
                app_id: "dep".into(),
                label: "Microsoft\\VC++".into(),
                auto_install: true,
                name: approved.map(str::to_string),
            });
            let mut steps = vec![
                (
                    "GET",
                    "/mobileApps?$filter=",
                    resp(200, json!({"value": []})),
                ),
                (
                    "GET",
                    "/mobileApps/dep?$select=",
                    resp(
                        200,
                        json!({"@odata.type": "#microsoft.graph.win32LobApp", "id": "dep",
                            "displayName": called}),
                    ),
                ),
            ];
            if goes_on {
                // Far enough: the app would be made now.
                steps.push(("POST", "/mobileApps", resp(400, json!({}))));
            }
            let http = Script::new(steps);
            let cancel = AtomicBool::new(false);
            let e = quick(&http, &cancel)
                .publish(&a, &file, None, &mut |_| {})
                .unwrap_err()
                .to_string();
            http.done();
            e
        };
        for called in ["Contoso Remote Admin", ""] {
            let e = publish(Some("Microsoft VC++"), called, false);
            assert!(
                e.contains(&format!(
                    "is \"{called}\" in Intune, not \"Microsoft VC++\" as approved"
                )),
                "{e}"
            );
        }
        // The same name, and one nobody approved by name: the publish goes on.
        for (approved, called) in [
            (Some("Microsoft VC++"), "microsoft vc++ "),
            (None, "Anything"),
        ] {
            let e = publish(approved, called, true);
            assert!(!e.contains("as approved"), "{e}");
        }
    }

    #[test]
    fn a_wrong_previous_app_is_not_superseded() {
        let tmp = tempfile::tempdir().unwrap();
        let file = package(tmp.path());
        let mut a = app();
        a.categories.clear();
        let http = Script::new(vec![
            (
                "GET",
                "/mobileApps?$filter=",
                resp(200, json!({"value": []})),
            ),
            (
                "GET",
                "/mobileApps/edr?$select=",
                resp(
                    200,
                    json!({"@odata.type": "#microsoft.graph.win32LobApp",
                    "displayName": "Contoso EDR Agent", "displayVersion": "7.2"}),
                ),
            ),
            // Stops right after the create: the supersedence was dropped before anything
            // was created, and the warning says why.
            (
                "POST",
                "/mobileApps",
                resp(500, json!({"error": {"message": "stop"}})),
            ),
        ]);
        let cancel = AtomicBool::new(false);
        let mut warnings = Vec::new();
        let e = quick(&http, &cancel)
            .publish(&a, &file, Some(("edr", Supersedence::Replace)), &mut |p| {
                if let Progress::Warning(w) = p {
                    warnings.push(w)
                }
            })
            .unwrap_err();
        assert!(e.to_string().contains("HTTP 500"));
        assert!(
            warnings[0].contains("Contoso EDR Agent") && warnings[0].contains("supersedes nothing")
        );
        http.done();
    }
}
