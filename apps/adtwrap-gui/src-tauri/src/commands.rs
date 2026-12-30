//! The commands the front end may call.
//!
//! Each one is a thin wrapper over `adtwrap-app` or the crates below it. Paths that come
//! from the front end are canonicalised and must lie inside a registered company folder.
//! The processes started here are Explorer with a checked path, Windows PowerShell with
//! the checked copy of `Publish-SCCM.ps1` (in a job, which stops it and what it started),
//! and `taskkill` to stop that script when the job could not be made; each by its full
//! path under the Windows folder.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use adtwrap_app::{BuildOptions, BuildReport, Env, NewPackage, NewRequest, Preview};
use adtwrap_core::ProjectDir;
use adtwrap_types::{Arch, Catalog, Diagnostic, InstallAs, Project};
use adtwrap_workspace::company::CompanyConfig;
use adtwrap_workspace::index::{self, Entry, Index};
use adtwrap_workspace::lock::{self, LockInfo};
use adtwrap_workspace::recent::Recent;
use adtwrap_workspace::{Company, PackagePath, Settings};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

type R<T> = Result<T, String>;

fn e(err: impl std::fmt::Display) -> String {
    err.to_string()
}

pub struct State {
    dir: PathBuf,
    settings: Mutex<Settings>,
    load_error: Option<String>,
    /// The project folder whose lock this window holds.
    open: Mutex<Option<PathBuf>>,
    /// For telling the front end the lock was lost.
    app: OnceLock<AppHandle>,
    /// The package the window has open and the step each was left on (`recent.toml`).
    recent: Mutex<Recent>,
    /// Files the packager chose outside the company folders, newest last: from the file
    /// picker or dropped on the window. See [`State::chosen`].
    handed: Mutex<Vec<String>>,
    /// Installers winget downloaded for the packager, with their manifests, newest last;
    /// a package made from one takes the manifest's values, switches and source.
    winget: Mutex<Vec<adtwrap_app::winget::Download>>,
}

/// How many chosen files [`State::chosen`] remembers.
const HANDED_MAX: usize = 64;

impl State {
    pub fn load() -> Self {
        let dir = std::env::var_os("ADTWRAP_SETTINGS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(adtwrap_workspace::app_data);
        let (settings, load_error) = match Settings::load(&dir) {
            Ok(s) => (s, None),
            Err(err) => (Settings::default(), Some(err.to_string())),
        };
        Self {
            recent: Mutex::new(Recent::load(&dir)),
            dir,
            settings: Mutex::new(settings),
            load_error,
            open: Mutex::new(None),
            app: OnceLock::new(),
            handed: Mutex::new(Vec::new()),
            winget: Mutex::new(Vec::new()),
        }
    }

    /// Remembers files the packager chose (the file picker, a drop on the window), so
    /// [`State::chosen`] lets them through.
    pub fn hand(&self, paths: impl IntoIterator<Item = String>) {
        let mut handed = self.handed.lock().expect("handed lock");
        for p in paths {
            handed.retain(|h| *h != p);
            handed.push(p);
        }
        let over = handed.len().saturating_sub(HANDED_MAX);
        handed.drain(..over);
    }

    /// A file outside the project to read: one the packager chose (exactly as the picker
    /// or the drop gave it), or one inside a registered company folder. Anything else is
    /// refused before it is touched, so a path the page made up, such as `\\host\share\x`,
    /// never reaches out to another computer.
    fn chosen(&self, path: &str) -> R<PathBuf> {
        if self
            .handed
            .lock()
            .expect("handed lock")
            .iter()
            .any(|h| h == path)
        {
            return Ok(PathBuf::from(path));
        }
        if lexically_inside(
            path,
            self.settings().companies.iter().map(|c| c.root.as_path()),
        ) {
            return Ok(self.guard(path)?.1);
        }
        Err(format!(
            "{path}: adtwrap reads only a file you picked or dropped on the window, or one in a company folder"
        ))
    }

    fn settings(&self) -> Settings {
        self.settings.lock().expect("settings lock").clone()
    }

    /// The settings as they apply to the company in use: what the company has decided for
    /// everyone (its deployment tools, its toolkit version) laid over the packager's own.
    /// For reading; what is saved is the packager's own ([`State::settings`]).
    fn effective(&self) -> Settings {
        let s = self.settings();
        match self.active() {
            Ok(company) => adtwrap_app::effective(&s, &company),
            Err(_) => s,
        }
    }

    fn save_settings(&self, s: Settings) -> R<Settings> {
        if self.load_error.is_some() {
            return Err(
                "settings.toml could not be read when adtwrap started; fix it before saving".into(),
            );
        }
        s.save(&self.dir).map_err(e)?;
        *self.settings.lock().expect("settings lock") = s.clone();
        Ok(s)
    }

    /// A registered company by name.
    fn named(&self, name: &str) -> R<Company> {
        let s = self.settings();
        let c = s
            .company(name)
            .ok_or_else(|| format!("No company named {name}"))?;
        Company::open(&c.name, &c.root).map_err(e)
    }

    fn active(&self) -> R<Company> {
        let s = self.settings();
        let c = s.active().ok_or("No company is selected")?;
        Company::open(&c.name, &c.root).map_err(e)
    }

    /// The company whose folder holds `path`, and the canonical path.
    fn guard(&self, path: &str) -> R<(Company, PathBuf)> {
        let p = std::fs::canonicalize(path).map_err(|err| format!("{path}: {err}"))?;
        let s = self.settings();
        let c = adtwrap_app::company_for(&s, &p).ok_or_else(|| {
            self.led_away(path)
                .unwrap_or_else(|| format!("{path} is not inside a registered company folder"))
        })?;
        // Both sides in the same canonical form, without the `\\?\` prefix, so the
        // package path can be taken relative to the root.
        let root = std::fs::canonicalize(&c.root).map_err(e)?;
        let company = Company::open(&c.name, Path::new(&display(&root))).map_err(e)?;
        Ok((company, PathBuf::from(display(&p))))
    }

    /// The package whose `Project` folder is `dir`, which [`State::guard`] made of `asked`.
    fn package(&self, company: &Company, dir: &Path, asked: &str) -> R<PackagePath> {
        PackagePath::from_project_dir(&company.root, dir).ok_or_else(|| {
            self.led_away(asked)
                .unwrap_or_else(|| "This is not a Project folder of a package".into())
        })
    }

    /// Why `path`, which looks like one in a company folder, turned out to be elsewhere: the
    /// link on the way to it. `None` when there is none.
    fn led_away(&self, path: &str) -> Option<String> {
        let s = self.settings();
        let link = link_below(path, s.companies.iter().map(|c| c.root.as_path()))?;
        Some(format!(
            "{} is a link; replace it with the file or folder itself",
            display(&link)
        ))
    }

    pub fn release(&self) {
        if let Some(dir) = self.open.lock().expect("open lock").take() {
            lock::release(&dir, &Env::current().lock_info());
        }
    }

    fn holds(&self, dir: &Path) -> bool {
        self.open.lock().expect("open lock").as_deref() == Some(dir)
    }

    /// Checks that this window still holds the lock on `dir` and refreshes it. When
    /// someone took it over, the window stops holding it and the front end is told.
    fn keep(&self, dir: &Path) -> R<()> {
        let Err(err) = lock::refresh(dir, &Env::current().lock_info()) else {
            return Ok(());
        };
        // A share out of reach leaves the lock ours; the write would fail anyway.
        if let adtwrap_workspace::Error::LockLost(by) = &err {
            self.lost(dir, by.as_deref().cloned());
            return Err(format!("{err}; nothing was written"));
        }
        Err(e(err))
    }

    fn lost(&self, dir: &Path, held_by: Option<LockInfo>) {
        {
            let mut open = self.open.lock().expect("open lock");
            if open.as_deref() != Some(dir) {
                return;
            }
            *open = None;
        }
        if let Some(app) = self.app.get() {
            let _ = app.emit(
                "lock-lost",
                LockLost {
                    project_dir: display(dir),
                    held_by,
                },
            );
        }
    }
}

/// A line for one of the log panes (`build-log`, `test-log`, `publish-log`), with the
/// package it is about as the front end named it: a line for a package that is no longer
/// open is dropped there.
#[derive(Clone, Serialize)]
struct LogLine {
    project_dir: String,
    line: String,
}

fn emit_line(app: &AppHandle, event: &str, project_dir: &str, line: impl Into<String>) {
    let _ = app.emit(
        event,
        LogLine {
            project_dir: project_dir.to_string(),
            line: line.into(),
        },
    );
}

#[derive(Clone, Serialize)]
struct LockLost {
    project_dir: String,
    held_by: Option<LockInfo>,
}

/// Refreshes the lock of the open package every [`lock::REFRESH`], so a package that
/// stays open is not taken for abandoned, and a window that lost its lock finds out
/// before the packager makes the next change.
pub fn keep_lock(app: AppHandle) {
    let state = app.state::<State>();
    let _ = state.app.set(app.clone());
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(lock::REFRESH);
            let state = app.state::<State>();
            let open = state.open.lock().expect("open lock").clone();
            if let Some(dir) = open {
                let _ = state.keep(&dir);
            }
        }
    });
}

fn data_url(path: &Path) -> Option<String> {
    let mime = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        _ => return None,
    };
    let bytes = std::fs::read(path).ok()?;
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

fn png_url(bytes: &[u8]) -> String {
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

/// Merges `patch` into `base`: objects key by key, everything else replaced.
fn merge(base: &mut Value, patch: Value) {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                match b.get_mut(&k) {
                    Some(slot) if v.is_object() => merge(slot, v),
                    _ => {
                        if v.is_null() {
                            b.remove(&k);
                        } else {
                            b.insert(k, v);
                        }
                    }
                }
            }
        }
        (b, p) => *b = p,
    }
}

fn patched<T: Serialize + for<'de> Deserialize<'de>>(value: &T, patch: Value) -> R<T> {
    let mut v = serde_json::to_value(value).map_err(e)?;
    merge(&mut v, patch);
    serde_json::from_value(v).map_err(e)
}

// ---------------------------------------------------------------- settings and companies

#[derive(Serialize)]
pub struct AppInfo {
    settings: Settings,
    settings_dir: String,
    settings_error: Option<String>,
    user: String,
    machine: String,
    cache_dir: String,
    sandbox_default: String,
    psadt_cached: Vec<String>,
    psadt_local: Vec<String>,
    version: &'static str,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn app_info(state: tauri::State<'_, State>) -> R<AppInfo> {
    let settings = state.settings();
    let cache = adtwrap_app::cache_dir(&settings);
    let env = Env::current();
    Ok(AppInfo {
        settings_dir: state.dir.display().to_string(),
        settings_error: state.load_error.clone(),
        user: env.user,
        machine: env.machine,
        cache_dir: cache.display().to_string(),
        sandbox_default: adtwrap_app::test::default_sandbox_root()
            .display()
            .to_string(),
        psadt_cached: adtwrap_psadt::cached_versions(&cache),
        psadt_local: adtwrap_psadt::local_module_versions(),
        version: env!("CARGO_PKG_VERSION"),
        settings,
    })
}

#[tauri::command(rename_all = "snake_case")]
pub fn settings_update(state: tauri::State<'_, State>, patch: Value) -> R<Settings> {
    let s = patched(&state.settings(), patch)?;
    if let Some(dir) = s
        .paths
        .sandbox
        .as_deref()
        .filter(|p| !p.as_os_str().is_empty())
    {
        adtwrap_app::test::check_sandbox_root(dir).map_err(e)?;
    }
    state.save_settings(s)
}

/// A folder a packager typed or picked, as a full path.
fn full_path(text: &str) -> R<PathBuf> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Choose a folder".into());
    }
    // A relative path would land in whatever folder adtwrap was started from.
    if !Path::new(text).is_absolute() {
        return Err(format!(
            "{text} is not a full path; give the whole path, such as \\\\server\\Packaging"
        ));
    }
    std::path::absolute(text).map_err(|err| format!("{text}: {err}"))
}

/// Sets up a new company in `root`. A folder that is a company already is refused: it is
/// joined through `companies_join`, under the name it has there, the same for everyone.
#[tauri::command(rename_all = "snake_case")]
pub fn company_create(state: tauri::State<'_, State>, name: String, root: String) -> R<Settings> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the company a name".into());
    }
    let root = full_path(&root)?;
    if Company::is_company(&root) {
        return Err(format!(
            "{} is a company folder already; add it with Find companies in a folder",
            display(&root)
        ));
    }
    let mut s = state.settings();
    // Checked before anything is made in the folder.
    s.add_company(name, &root).map_err(e)?;
    let mut company = Company::init(name, &root).map_err(e)?;
    // The name the next packager to join gets for it.
    company.config.name = Some(name.into());
    company.save().map_err(e)?;
    state.save_settings(s)
}

/// A company folder found in a shared folder, and the company it is here already.
#[derive(Serialize)]
pub struct FoundCompany {
    #[serde(flatten)]
    found: adtwrap_workspace::company::Found,
    root_text: String,
    /// The name it is added under, when it is.
    added: Option<String>,
}

fn found_in(settings: &Settings, root: &Path) -> R<Vec<FoundCompany>> {
    Ok(adtwrap_workspace::company::discover(root)
        .map_err(e)?
        .into_iter()
        .map(|found| FoundCompany {
            added: settings.company_at(&found.root).map(|c| c.name.clone()),
            root_text: display(&found.root),
            found,
        })
        .collect())
}

/// The company folders in `root`, the folder a team keeps its companies in.
#[tauri::command(rename_all = "snake_case")]
pub async fn companies_discover(
    state: tauri::State<'_, State>,
    root: String,
) -> R<Vec<FoundCompany>> {
    let root = full_path(&root)?;
    let settings = state.settings();
    blocking(move || found_in(&settings, &root)).await
}

/// The companies in the folders this packager has looked in before that are not added yet:
/// the ones a colleague has set up since.
#[tauri::command(rename_all = "snake_case")]
pub async fn companies_pending(state: tauri::State<'_, State>) -> R<Vec<FoundCompany>> {
    let settings = state.settings();
    blocking(move || {
        Ok(settings
            .company_roots
            .iter()
            .filter_map(|root| found_in(&settings, root).ok())
            .flatten()
            .filter(|f| f.added.is_none() && f.found.problem.is_none())
            .collect())
    })
    .await
}

/// Adds the company folders `roots`, each under the name it has in its own settings, and
/// remembers `from`, the folder they were found in. Nothing is created in them, and
/// nothing is added unless all of them can be.
#[tauri::command(rename_all = "snake_case")]
pub fn companies_join(
    state: tauri::State<'_, State>,
    roots: Vec<String>,
    from: Option<String>,
) -> R<Settings> {
    let mut s = state.settings();
    for root in &roots {
        let root = full_path(root)?;
        let company = Company::join(&root).map_err(e)?;
        s.add_company(&company.name, &root).map_err(e)?;
    }
    if let Some(from) = from.filter(|f| !f.trim().is_empty()) {
        let from = full_path(&from)?;
        if !s.company_roots.contains(&from) {
            s.company_roots.push(from);
        }
    }
    state.save_settings(s)
}

#[tauri::command(rename_all = "snake_case")]
pub fn company_remove(state: tauri::State<'_, State>, name: String) -> R<Settings> {
    let mut s = state.settings();
    s.remove_company(&name);
    if s.active_company.as_deref() == Some(&name) {
        s.active_company = s.companies.first().map(|c| c.name.clone());
    }
    state.save_settings(s)
}

#[tauri::command(rename_all = "snake_case")]
pub fn company_use(state: tauri::State<'_, State>, name: String) -> R<Settings> {
    let mut s = state.settings();
    if s.company(&name).is_none() {
        return Err(format!("No company named {name}"));
    }
    s.active_company = Some(name);
    state.release();
    state.save_settings(s)
}

#[derive(Serialize)]
pub struct CompanyView {
    name: String,
    root: String,
    config: CompanyConfig,
    templates: Vec<String>,
    /// The templates with their descriptions, for the pickers.
    template_info: Vec<TemplateEntry>,
    /// `company.toml` still has defaults that now belong in a template.
    legacy_defaults: bool,
    pfx_password_set: bool,
    /// Whether this packager may change the company's settings and templates: whether the
    /// folder's permissions let them write in `.adtwrap`.
    writable: bool,
    /// Whether they cannot be changed because `.adtwrap` is a link.
    linked: bool,
    /// Why the templates could not be listed, when they could not.
    templates_problem: Option<String>,
}

#[derive(Serialize)]
pub struct TemplateEntry {
    name: String,
    description: Option<String>,
    is_default: bool,
}

fn company_view(c: &Company) -> CompanyView {
    let (templates, templates_problem) = match c.read_templates() {
        Ok(t) => (t, None),
        Err(err) => (Vec::new(), Some(e(err))),
    };
    CompanyView {
        writable: c.writable(),
        linked: c.linked(),
        templates_problem,
        name: c.name.clone(),
        root: c.root.display().to_string(),
        config: c.config.clone(),
        template_info: templates
            .iter()
            .map(|n| TemplateEntry {
                name: n.clone(),
                description: c.template(n).ok().and_then(|t| t.settings.description),
                is_default: c.config.default_template.as_deref() == Some(n),
            })
            .collect(),
        legacy_defaults: c.has_legacy_defaults(),
        templates,
        pfx_password_set: adtwrap_workspace::secret::get(&adtwrap_app::sign::pfx_secret(&c.name))
            .ok()
            .flatten()
            .is_some(),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn company_get(state: tauri::State<'_, State>, name: String) -> R<CompanyView> {
    Ok(company_view(&state.named(&name)?))
}

#[tauri::command(rename_all = "snake_case")]
pub fn company_save(state: tauri::State<'_, State>, name: String, patch: Value) -> R<CompanyView> {
    // Read, changed and written back in the company's turn, so a colleague's change to
    // another field at the same moment is not written over.
    let root = state.named(&name)?.root;
    let _turn = adtwrap_workspace::lock::company(&root).map_err(e)?;
    let mut company = state.named(&name)?;
    company.config = patched(&company.config, patch)?;
    company.save().map_err(e)?;
    Ok(company_view(&company))
}

/// The patterns in a company's `.adtwrap\footprint-ignore.txt`.
#[tauri::command(rename_all = "snake_case")]
pub fn company_ignore_get(state: tauri::State<'_, State>, name: String) -> R<Vec<String>> {
    Ok(adtwrap_app::company_ignore(&state.named(&name)?))
}

/// Rewrites a company's `.adtwrap\footprint-ignore.txt` with `patterns`; the file name is
/// fixed and the folder is the company's own, so nothing else can be written.
#[tauri::command(rename_all = "snake_case")]
pub fn company_ignore_set(
    state: tauri::State<'_, State>,
    name: String,
    patterns: Vec<String>,
    was: Option<Vec<String>>,
) -> R<Vec<String>> {
    adtwrap_app::set_company_ignore(&state.named(&name)?, &patterns, was.as_deref()).map_err(e)
}

// ---------------------------------------------------------------- templates

#[derive(Serialize)]
pub struct TemplateView {
    name: String,
    dir: String,
    settings: adtwrap_types::TemplateSettings,
    /// Laid over `Release\PSADT` at build.
    files: Vec<String>,
    /// What is wrong, by key.
    problems: Vec<(String, String)>,
    /// The branding images as data URLs, by field (`icon`, `icon_dark`, `banner`).
    images: std::collections::BTreeMap<String, String>,
    /// The template has its own `Invoke-AppDeployToolkit.ps1`.
    has_script: bool,
    /// The mark of that script as read with the template, so it can be removed without
    /// opening it, and not over a colleague's newer one.
    script_mark: String,
    /// The mark of the settings as read; a save names it (`read_as`), and is refused when
    /// someone else has saved the template since.
    version: String,
}

/// A template's script with the mark it had when read.
#[derive(Serialize)]
pub struct TemplateScript {
    text: String,
    mark: String,
}

/// What saving a template's script gave: what the script lacks, and its new mark.
#[derive(Serialize)]
pub struct ScriptSaved {
    problems: Vec<String>,
    mark: String,
}

const SCRIPT: &str = "Invoke-AppDeployToolkit.ps1";

fn template_view(t: adtwrap_workspace::Template) -> TemplateView {
    let mut problems = t.settings.problems();
    let b = &t.settings.branding;
    let mut images = std::collections::BTreeMap::new();
    for (field, rel) in [
        ("icon", &b.icon),
        ("icon_dark", &b.icon_dark),
        ("banner", &b.banner),
    ] {
        let Some(rel) = rel else { continue };
        match t
            .asset(rel)
            .filter(|p| p.is_file())
            .and_then(|p| data_url(&p))
        {
            Some(url) => {
                images.insert(field.to_string(), url);
            }
            None => problems.push((
                format!("branding.{field}"),
                format!("{rel} is not an image in the template folder"),
            )),
        }
    }
    let script = t.dir.join(SCRIPT);
    if let Ok(text) = std::fs::read_to_string(&script) {
        problems.extend(
            adtwrap_gen::script::skeleton_problems(&text)
                .into_iter()
                .map(|p| ("script".to_string(), p)),
        );
    }
    TemplateView {
        name: t.name.clone(),
        dir: display(&t.dir),
        files: t.files(),
        problems,
        images,
        has_script: script.is_file(),
        script_mark: adtwrap_workspace::template::file_mark(&script),
        version: adtwrap_workspace::template::file_mark(
            &t.dir.join(adtwrap_types::template::TEMPLATE_FILE),
        ),
        settings: t.settings,
    }
}

#[tauri::command(rename_all = "snake_case")]
pub fn template_get(
    state: tauri::State<'_, State>,
    company: String,
    name: String,
) -> R<TemplateView> {
    let c = state.named(&company)?;
    Ok(template_view(c.template(&name).map_err(e)?))
}

#[tauri::command(rename_all = "snake_case")]
pub fn template_save(
    state: tauri::State<'_, State>,
    company: String,
    name: String,
    settings: adtwrap_types::TemplateSettings,
    read_as: Option<String>,
) -> R<TemplateView> {
    let c = state.named(&company)?;
    c.template(&name).map_err(e)?;
    c.save_template(&name, &settings, read_as.as_deref())
        .map_err(e)?;
    Ok(template_view(c.template(&name).map_err(e)?))
}

/// A new template: empty, a copy of `from`, or `settings` (taken from the open package).
#[tauri::command(rename_all = "snake_case")]
pub fn template_create(
    state: tauri::State<'_, State>,
    company: String,
    name: String,
    from: Option<String>,
    settings: Option<adtwrap_types::TemplateSettings>,
) -> R<CompanyView> {
    let c = state.named(&company)?;
    c.create_template(name.trim(), from.as_deref(), &settings.unwrap_or_default())
        .map_err(e)?;
    Ok(company_view(&c))
}

#[tauri::command(rename_all = "snake_case")]
pub fn template_rename(
    state: tauri::State<'_, State>,
    company: String,
    from: String,
    to: String,
) -> R<CompanyView> {
    let mut c = state.named(&company)?;
    c.rename_template(&from, to.trim()).map_err(e)?;
    Ok(company_view(&c))
}

#[tauri::command(rename_all = "snake_case")]
pub fn template_delete(
    state: tauri::State<'_, State>,
    company: String,
    name: String,
) -> R<CompanyView> {
    let mut c = state.named(&company)?;
    c.delete_template(&name).map_err(e)?;
    Ok(company_view(&c))
}

/// Moves `company.toml`'s old defaults and branding into a template.
#[tauri::command(rename_all = "snake_case")]
pub fn template_move_defaults(state: tauri::State<'_, State>, company: String) -> R<CompanyView> {
    let mut c = state.named(&company)?;
    c.move_defaults_to_template().map_err(e)?;
    Ok(company_view(&c))
}

/// Asks for an image and copies it into the template's `branding` folder. Returns the
/// path to store, or `None` when the packager cancelled.
#[tauri::command(rename_all = "snake_case")]
pub async fn template_pick_image(
    app: AppHandle,
    state: tauri::State<'_, State>,
    company: String,
    name: String,
) -> R<Option<String>> {
    let c = state.named(&company)?;
    c.template(&name).map_err(e)?;
    let picked = file_dialog(&app)
        .add_filter("Images", &["png", "jpg", "jpeg"])
        .blocking_pick_file();
    let Some(f) = picked else { return Ok(None) };
    let src = f.into_path().map_err(e)?;
    c.add_template_image(&name, &src).map(Some).map_err(e)
}

/// The template's own script; `create` first copies the toolkit's in when it has none.
#[tauri::command(rename_all = "snake_case")]
pub fn template_script_get(
    state: tauri::State<'_, State>,
    company: String,
    name: String,
    create: bool,
) -> R<Option<TemplateScript>> {
    let c = state.named(&company)?;
    let path = c.template(&name).map_err(e)?.dir.join(SCRIPT);
    if !path.is_file() {
        if !create {
            return Ok(None);
        }
        let settings = state.effective();
        let version = &settings.psadt.default_version;
        // Checked against the packager's record of the verified toolkit, and the very bytes
        // checked are written: the cache may be shared.
        let script =
            adtwrap_psadt::verified_file(&adtwrap_app::cache_dir(&settings), version, SCRIPT)
                .map_err(e)?
                .ok_or_else(|| {
                    format!(
                        "PSAppDeployToolkit {version} is not downloaded and verified yet; build a package or fetch it in Settings > Toolkit first"
                    )
                })?;
        // In the company's turn: a colleague may be adding the script at the same moment.
        let _turn = adtwrap_workspace::lock::company(&c.root).map_err(e)?;
        if !path.is_file() {
            c.write_file(&path, &script).map_err(e)?;
        }
    }
    let text = std::fs::read_to_string(&path).map_err(e)?;
    Ok(Some(TemplateScript {
        mark: adtwrap_workspace::template::file_mark(&path),
        text,
    }))
}

/// A company's or a template's extension module, with the mark it had when read and the
/// functions in it.
#[derive(Serialize)]
pub struct Extensions {
    text: String,
    mark: String,
    /// The functions read from it, as steps and the editors will offer them.
    functions: Vec<adtwrap_types::CommandInfo>,
    path: String,
}

fn extensions_file(c: &Company, template: Option<&str>) -> R<PathBuf> {
    c.extensions_module(template).ok_or_else(|| {
        format!(
            "There is no template named {}",
            template.unwrap_or_default()
        )
    })
}

fn extensions_view(path: &Path, text: String) -> Extensions {
    Extensions {
        mark: adtwrap_workspace::template::file_mark(path),
        functions: adtwrap_catalog::extensions::commands_in(&text),
        path: display(path),
        text,
    }
}

/// The extension module of `template`, or the company's own without one. With `create`, a
/// missing one starts as the toolkit's example module, checked as a build checks it.
#[tauri::command(rename_all = "snake_case")]
pub fn extensions_get(
    state: tauri::State<'_, State>,
    company: String,
    template: Option<String>,
    create: bool,
) -> R<Option<Extensions>> {
    let c = state.named(&company)?;
    let path = extensions_file(&c, template.as_deref())?;
    if !path.is_file() {
        if !create {
            return Ok(None);
        }
        let settings = adtwrap_app::effective(&state.settings(), &c);
        let version = &settings.psadt.default_version;
        let rel = Path::new(adtwrap_workspace::extensions::DIR)
            .join(adtwrap_workspace::extensions::MODULE);
        let example = adtwrap_psadt::verified_file(
            &adtwrap_app::cache_dir(&settings),
            version,
            &rel.to_string_lossy(),
        )
        .map_err(e)?
        .ok_or_else(|| {
            format!(
                "PSAppDeployToolkit {version} is not downloaded and verified yet; fetch it in Settings > Toolkit first"
            )
        })?;
        // In the company's turn: a colleague may be adding it at the same moment.
        let _turn = adtwrap_workspace::lock::company(&c.root).map_err(e)?;
        if !path.is_file() {
            c.write_file(&path, &example).map_err(e)?;
        }
    }
    let text = std::fs::read_to_string(&path).map_err(e)?;
    Ok(Some(extensions_view(&path, text)))
}

/// Writes an extension module. `read_as` is the mark it had when read: one someone else
/// has saved since is left as it is. An empty text removes it, so the company's (for a
/// template) or the toolkit's example (for the company) is used again.
#[tauri::command(rename_all = "snake_case")]
pub fn extensions_save(
    state: tauri::State<'_, State>,
    company: String,
    template: Option<String>,
    text: String,
    read_as: Option<String>,
) -> R<Option<Extensions>> {
    let c = state.named(&company)?;
    let path = extensions_file(&c, template.as_deref())?;
    let _turn = adtwrap_workspace::lock::company(&c.root).map_err(e)?;
    if read_as
        .as_ref()
        .is_some_and(|mark| *mark != adtwrap_workspace::template::file_mark(&path))
    {
        return Err(
            "The extension module was changed by someone else since it was read here; reload it and make the change again"
                .into(),
        );
    }
    if text.trim().is_empty() {
        if path.is_file() {
            if read_as.is_none() {
                return Err(
                    "Not removed: it was not read here first, so a colleague's newer one could be lost; reload and remove it again"
                        .into(),
                );
            }
            c.remove_file(&path).map_err(e)?;
        }
        return Ok(None);
    }
    c.write_file(&path, text.as_bytes()).map_err(e)?;
    Ok(Some(extensions_view(&path, text)))
}

/// Writes the template's script and says what it lacks; an empty text removes it, so the
/// toolkit's is used.
#[tauri::command(rename_all = "snake_case")]
pub fn template_script_save(
    state: tauri::State<'_, State>,
    company: String,
    name: String,
    text: String,
    read_as: Option<String>,
) -> R<ScriptSaved> {
    let c = state.named(&company)?;
    let path = c.template(&name).map_err(e)?.dir.join(SCRIPT);
    let _turn = adtwrap_workspace::lock::company(&c.root).map_err(e)?;
    // The whole text comes from one window: a script someone else has saved since it was
    // read here is left as it is.
    if read_as
        .as_ref()
        .is_some_and(|mark| *mark != adtwrap_workspace::template::file_mark(&path))
    {
        return Err(format!(
            "The script of the template {name} was changed by someone else since it was read here; reload it and make the change again"
        ));
    }
    if text.trim().is_empty() {
        if path.is_file() {
            if read_as.is_none() {
                return Err(
                    "Not removed: it was not read here first, so a colleague's newer one could be lost; reload and remove it again"
                        .into(),
                );
            }
            c.remove_file(&path).map_err(e)?;
        }
        return Ok(ScriptSaved {
            problems: Vec::new(),
            mark: String::new(),
        });
    }
    c.write_file(&path, text.as_bytes()).map_err(e)?;
    Ok(ScriptSaved {
        problems: adtwrap_gen::script::skeleton_problems(&text),
        mark: adtwrap_workspace::template::file_mark(&path),
    })
}

/// The keys of the toolkit's `config.psd1`, with their defaults and comments, for the
/// config tables; empty until the toolkit has been downloaded.
#[tauri::command(rename_all = "snake_case")]
pub fn config_keys(state: tauri::State<'_, State>) -> Vec<adtwrap_gen::psd1::Key> {
    let settings = state.effective();
    adtwrap_psadt::cached(
        &adtwrap_app::cache_dir(&settings),
        &settings.psadt.default_version,
    )
    .and_then(|t| std::fs::read_to_string(t.dir.join("Config").join("config.psd1")).ok())
    .map(|text| adtwrap_gen::psd1::keys(&text))
    .unwrap_or_default()
}

/// The package the window had open when it closed, when it is still there and belongs to
/// the active company.
#[tauri::command(rename_all = "snake_case")]
pub fn recent_open(state: tauri::State<'_, State>) -> Option<String> {
    let dir = state.recent.lock().expect("recent lock").open.clone()?;
    let company = state.active().ok()?;
    let (owner, dir) = state.guard(&dir.display().to_string()).ok()?;
    (owner.name.eq_ignore_ascii_case(&company.name)
        && dir.join(adtwrap_types::PROJECT_FILE).is_file())
    .then(|| display(&dir))
}

/// Notes what the window has open: `project_dir` on `step`, or nothing (`None`) after the
/// package was closed.
#[tauri::command(rename_all = "snake_case")]
pub fn recent_note(
    state: tauri::State<'_, State>,
    project_dir: Option<String>,
    step: Option<String>,
) -> R<()> {
    let dir = match project_dir {
        Some(d) => Some(state.guard(&d)?.1),
        None => None,
    };
    let mut recent = state.recent.lock().expect("recent lock");
    if let (Some(dir), Some(step)) = (&dir, step.filter(|s| !s.is_empty() && s.len() < 40)) {
        recent.set_step(dir, &step);
    }
    recent.open = dir;
    recent.save(&state.dir).map_err(e)
}

// ---------------------------------------------------------------- packages

#[derive(Serialize)]
pub struct IndexView {
    company: String,
    root: String,
    entries: Vec<Entry>,
    apps: usize,
    ms: u128,
    /// Read from `index.json` rather than the folders.
    cached: bool,
}

/// The package index of the company in use. Without `rescan` and `check` it is read from
/// `index.json` as it is. With `check`, it is then brought in line with the folders by
/// listing them (packages added or removed outside adtwrap), without reading every
/// package again. With `rescan`, or without an index, every package is read: slow on a
/// share with many packages, and what Rescan is for.
#[tauri::command(rename_all = "snake_case")]
pub async fn index(
    state: tauri::State<'_, State>,
    rescan: bool,
    check: Option<bool>,
) -> R<IndexView> {
    let company = state.active()?;
    let t = std::time::Instant::now();
    let root = company.root.clone();
    let check = check.unwrap_or(false);
    let (idx, cached) = blocking(move || {
        Ok(match (rescan, Index::load(&root)) {
            (false, Some(mut i)) if check => {
                let (added, dropped) = i.reconcile(&root);
                if !added.is_empty() || !dropped.is_empty() {
                    // Onto the index as it is now, in the company's turn: a colleague's
                    // build may have written it since it was read here.
                    let _turn = adtwrap_workspace::lock::company(&root);
                    let mut now = Index::load(&root).unwrap_or_default();
                    now.schema = 1;
                    for e in &dropped {
                        if let Ok(p) = PackagePath::new(&root, &e.vendor, &e.app, &e.version) {
                            now.remove(&p);
                        }
                    }
                    for e in added {
                        now.upsert(e);
                    }
                    let _ = now.save(&root);
                    i = now;
                }
                (i, false)
            }
            (false, Some(i)) => (i, true),
            _ => {
                let i = index::scan(&root).map_err(e)?;
                let _turn = adtwrap_workspace::lock::company(&root);
                let _ = i.save(&root);
                (i, false)
            }
        })
    })
    .await?;
    Ok(IndexView {
        company: company.name.clone(),
        root: company.root.display().to_string(),
        apps: idx.app_count(),
        entries: idx.entries,
        ms: t.elapsed().as_millis(),
        cached,
    })
}

fn names(dir: &Path, prefix: &str) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            if e.path().is_dir() {
                format!("{prefix}{n}\\")
            } else {
                format!("{prefix}{n}")
            }
        })
        .collect();
    out.sort_by_key(|n| n.to_ascii_lowercase());
    out
}

#[derive(Serialize)]
pub struct PackageView {
    dir: String,
    project_dir: String,
    entry: Entry,
    icon: Option<String>,
    revision: Option<String>,
    handover: Option<String>,
    lock: Option<LockInfo>,
    lock_is_mine: bool,
    /// The lock has not been refreshed for so long that the package counts as left open:
    /// opening it takes it, without a takeover.
    lock_is_stale: bool,
    documentation: Vec<String>,
    documentation_dir: String,
    project: Vec<String>,
    release: Vec<String>,
    versions: Vec<String>,
    /// The architectures the package installs for: its own and its variants', lowercase.
    archs: Vec<String>,
}

/// The text under the first heading that mentions "handover", up to the next heading.
fn handover(notes: &str) -> Option<String> {
    let mut lines = notes.lines().skip_while(|l| {
        !(l.trim_start().starts_with('#') && l.to_ascii_lowercase().contains("handover"))
    });
    lines.next()?;
    let text: Vec<&str> = lines
        .take_while(|l| !l.trim_start().starts_with('#'))
        .filter(|l| !l.trim_start().starts_with("<!--"))
        .collect();
    let text = text.join("\n").trim().to_string();
    (!text.is_empty()).then_some(text)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn package(
    state: tauri::State<'_, State>,
    vendor: String,
    app: String,
    version: String,
) -> R<PackageView> {
    let company = state.active()?;
    let p = PackagePath::new(&company.root, &vendor, &app, &version).map_err(e)?;
    if !p.exists() {
        return Err(format!("{} does not exist", p.dir().display()));
    }
    let project = ProjectDir::open(&p.project()).ok();
    let icon = project
        .as_ref()
        .and_then(|pd| {
            let icon = pd.project.app.icon.as_deref()?;
            adtwrap_core::join_inside(&pd.root, icon)
        })
        .and_then(|i| data_url(&i));
    let notes = std::fs::read_to_string(p.documentation().join(adtwrap_workspace::package::NOTES))
        .unwrap_or_default();
    let held = lock::read(&p.project());
    let me = Env::current();
    let mut release = Vec::new();
    for sub in ["PSADT", "Intune", "SCCM", "WorkspaceONE", "Detection"] {
        let d = p.release().join(sub);
        if sub == "PSADT" {
            if d.is_dir() {
                release.push("PSADT\\".to_string());
            }
        } else {
            release.extend(names(&d, &format!("{sub}\\")));
        }
    }
    let mut project_files = vec![];
    if p.project().join(adtwrap_types::PROJECT_FILE).is_file() {
        project_files.push(adtwrap_types::PROJECT_FILE.to_string());
    }
    for sub in ["Files", "SupportFiles", "Assets"] {
        let inner = names(&p.project().join(sub), &format!("{sub}\\"));
        if inner.is_empty() {
            project_files.push(format!("{sub}\\"));
        } else {
            project_files.extend(inner);
        }
    }
    Ok(PackageView {
        dir: p.dir().display().to_string(),
        project_dir: p.project().display().to_string(),
        entry: index::entry_for(&p),
        icon,
        revision: project.as_ref().map(|pd| pd.project.app.revision.clone()),
        handover: handover(&notes),
        lock_is_stale: held
            .as_ref()
            .is_some_and(|h| h.is_stale(me.lock_info().since_epoch)),
        lock_is_mine: held
            .as_ref()
            .is_some_and(|h| h.same_packager(&me.lock_info())),
        lock: held,
        documentation: names(&p.documentation(), ""),
        documentation_dir: p.documentation().display().to_string(),
        project: project_files,
        release,
        versions: p.siblings(),
        archs: project.as_ref().map_or_else(Vec::new, |pd| {
            let own = &pd.project;
            let mut all = vec![own.app.arch.as_str().to_string()];
            all.extend(
                own.variants
                    .iter()
                    .filter_map(|v| v.arch)
                    .map(|a| a.os_architecture().to_ascii_lowercase()),
            );
            all
        }),
    })
}

#[derive(Serialize)]
pub struct DocView {
    name: String,
    path: String,
    size: u64,
    modified: Option<String>,
    text: Option<String>,
    image: Option<String>,
}

const TEXT_EXT: &[&str] = &[
    "md", "txt", "log", "json", "toml", "ps1", "psd1", "xml", "csv",
];

#[tauri::command(rename_all = "snake_case")]
pub async fn read_doc(state: tauri::State<'_, State>, path: String) -> R<DocView> {
    let (_, p) = state.guard(&path)?;
    let meta = std::fs::metadata(&p).map_err(e)?;
    let ext = p
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let text = if TEXT_EXT.contains(&ext.as_str()) && meta.len() < 4 * 1024 * 1024 {
        Some(String::from_utf8_lossy(&std::fs::read(&p).map_err(e)?).into_owned())
    } else {
        None
    };
    Ok(DocView {
        name: p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        modified: meta.modified().ok().map(|t| {
            let secs = t
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            secs.to_string()
        }),
        size: meta.len(),
        image: if meta.len() < 8 * 1024 * 1024 {
            data_url(&p)
        } else {
            None
        },
        text,
        path: display(&p),
    })
}

/// A canonical path without the `\\?\` prefix Windows adds.
pub(crate) fn display(p: &Path) -> String {
    let s = p.display().to_string();
    s.strip_prefix(r"\\?\UNC\")
        .map(|r| format!(r"\\{r}"))
        .or_else(|| s.strip_prefix(r"\\?\").map(str::to_string))
        .unwrap_or(s)
}

/// Whether `path` names something under one of `roots`, judged from the text alone (no
/// file is touched): an absolute path, no `.` or `..` part, and one of the roots in front,
/// whole parts and either case.
fn lexically_inside<'a>(path: &str, roots: impl IntoIterator<Item = &'a Path>) -> bool {
    use std::path::Component;
    let p = Path::new(path);
    if !p.is_absolute()
        || p.components()
            .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
    {
        return false;
    }
    let parts = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    let have = parts(p);
    roots.into_iter().any(|root| {
        let want = parts(root);
        !want.is_empty() && have.len() > want.len() && have[..want.len()] == want[..]
    })
}

/// The first link on the way from one of `roots` to `path`, which lies under it by its text.
fn link_below<'a>(path: &str, roots: impl IntoIterator<Item = &'a Path>) -> Option<PathBuf> {
    let depth = roots
        .into_iter()
        .filter(|r| lexically_inside(path, [*r]))
        .map(|r| r.components().count())
        .max()?;
    let mut parts = Path::new(path).components();
    let mut at: PathBuf = parts.by_ref().take(depth).collect();
    parts.find_map(|part| {
        at.push(part);
        std::fs::symlink_metadata(&at)
            .is_ok_and(|m| m.file_type().is_symlink())
            .then(|| at.clone())
    })
}

// ---------------------------------------------------------------- the open project

#[derive(Serialize)]
pub struct OpenView {
    project_dir: String,
    project: Project,
    read_only: bool,
    /// Who else holds the package, when it was opened read-only because of them.
    held_by: Option<LockInfo>,
    files: Vec<String>,
    icon: Option<String>,
    notes: String,
    changelog: Option<String>,
    documentation: Vec<String>,
    documentation_dir: String,
    company: String,
    /// The step the package was left on, from `recent.toml`.
    last_step: Option<String>,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn open_project(
    state: tauri::State<'_, State>,
    project_dir: String,
    mode: String,
) -> R<OpenView> {
    let (company, dir) = state.guard(&project_dir)?;
    let pd = ProjectDir::open(&dir).map_err(e)?;
    let package = state.package(&company, &pd.root, &project_dir)?;
    // Opening the package this window holds again (after an operation rewrote it) keeps
    // the lock, or finds it lost; it never takes it back from another window.
    let reopen = mode == "normal" && state.holds(&dir);
    let reopen_lost = reopen && state.keep(&dir).is_err() && !state.holds(&dir);
    if !reopen {
        state.release();
    }
    let me = Env::current().lock_info();
    let (read_only, held_by) = match mode.as_str() {
        _ if reopen_lost => (true, lock::read(&dir)),
        _ if reopen => (false, None),
        "readonly" => (true, lock::read(&dir)),
        "takeover" => {
            lock::take_over(&dir, &me).map_err(e)?;
            (false, None)
        }
        _ => match lock::acquire(&dir, &me) {
            Ok(()) => (false, None),
            Err(adtwrap_workspace::Error::Locked { .. }) => (true, lock::read(&dir)),
            // The lock file was in use for longer than the wait, on a slow share: someone
            // is opening the package right now, so it is opened read-only here.
            Err(adtwrap_workspace::Error::Io(_, ref io))
                if matches!(io.raw_os_error(), Some(32 | 33)) =>
            {
                (true, lock::read(&dir))
            }
            Err(err) => return Err(e(err)),
        },
    };
    if !read_only {
        *state.open.lock().expect("open lock") = Some(dir.clone());
    }
    let docs = package.documentation();
    Ok(OpenView {
        project_dir: display(&dir),
        icon: pd
            .project
            .app
            .icon
            .as_deref()
            .and_then(|i| adtwrap_core::join_inside(&pd.root, i))
            .and_then(|i| data_url(&i)),
        files: pd.package_files(),
        notes: std::fs::read_to_string(docs.join(adtwrap_workspace::package::NOTES))
            .unwrap_or_default(),
        changelog: std::fs::read_to_string(docs.join(adtwrap_workspace::package::CHANGELOG)).ok(),
        documentation: names(&docs, ""),
        documentation_dir: display(&docs),
        company: company.name,
        last_step: state
            .recent
            .lock()
            .expect("recent lock")
            .step(&dir)
            .map(str::to_string),
        project: pd.project,
        read_only,
        held_by,
    })
}

#[tauri::command(rename_all = "snake_case")]
pub fn close_project(state: tauri::State<'_, State>) {
    state.release();
}

/// Closes the window once the front end has saved what was pending.
#[tauri::command(rename_all = "snake_case")]
pub fn quit(window: tauri::Window) -> R<()> {
    window.destroy().map_err(|e| e.to_string())
}

/// The SignServer sign-in typed into the Build dialog; it lives for one build.
#[derive(serde::Deserialize)]
pub struct SignInDto {
    /// The address the dialog showed; the build sends the password to no other.
    url: String,
    user: String,
    password: String,
}

/// The SignServer address when the package's company signs with SignServer, so the window
/// asks for the user name and password before it builds.
#[tauri::command(rename_all = "snake_case")]
pub async fn sign_in_needed(
    app: AppHandle,
    state: tauri::State<'_, State>,
    project_dir: String,
) -> R<Option<String>> {
    let (company, _) = state.guard(&project_dir)?;
    if !adtwrap_app::sign::needs_login(&company) {
        return Ok(None);
    }
    let url = adtwrap_app::sign::signserver_url(&company)
        .map_err(e)?
        .to_string();
    confirmed(&app, &company, &adtwrap_app::trust::Setting::SIGNING, true).await?;
    Ok(Some(url))
}

/// Asks the packager to confirm the servers and the certificate among `settings` that the
/// company's settings name and they have not confirmed (see [`adtwrap_app::trust`]). The
/// question is Windows' own, so nothing in the page can answer it. After a No, only what
/// someone starts by hand (`again`) asks about the same value again.
async fn confirmed(
    app: &AppHandle,
    company: &Company,
    settings: &'static [adtwrap_app::trust::Setting],
    again: bool,
) -> R<()> {
    use adtwrap_app::trust;
    // One question at a time: the lists of the Publish step are read side by side.
    static ASKING: std::sync::Mutex<Vec<(PathBuf, Vec<trust::Pending>)>> =
        std::sync::Mutex::new(Vec::new());
    let (app, company) = (app.clone(), company.clone());
    blocking(move || {
        let mut refused = ASKING.lock().map_err(e)?;
        let pending = trust::pending(&company, settings);
        if pending.is_empty() {
            return Ok(());
        }
        let not_confirmed = Err(
            "Not confirmed: the servers or the certificate in the company's settings".to_string(),
        );
        let this = (company.root.clone(), pending);
        if !again && refused.contains(&this) {
            return not_confirmed;
        }
        let list: Vec<String> = this
            .1
            .iter()
            .map(|p| {
                let line = p.to_string();
                let short: String = line.chars().take(400).collect();
                format!("\u{2022} {short}")
            })
            .collect();
        let text = format!(
            "The settings of {} name these, and you have not confirmed them:\n\n{}\n\nAnyone who can write in the company folder can change them, and they get your sign-in or have you sign.\n\nPress OK only when you know they are right.",
            company.name,
            list.join("\n\n")
        );
        let window = app.get_webview_window("main");
        if !crate::ask::ok_or_cancel(window.as_ref(), "Confirm the company's settings", &text) {
            if !refused.contains(&this) {
                refused.push(this);
            }
            return not_confirmed;
        }
        refused.retain(|r| *r != this);
        trust::confirm(&company, &this.1).map_err(e)
    })
    .await
}

fn writable(state: &State, project_dir: &str) -> R<(Company, PathBuf)> {
    let (c, dir) = state.guard(project_dir)?;
    if !state.holds(&dir) {
        return Err("The package is open read-only".into());
    }
    state.keep(&dir)?;
    Ok((c, dir))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn save_project(
    state: tauri::State<'_, State>,
    project_dir: String,
    project: Project,
    base: Option<Project>,
) -> R<Project> {
    let (_, dir) = writable(&state, &project_dir)?;
    match base {
        Some(base) => adtwrap_app::save_project_since(&dir, &base, &project).map_err(e),
        None => adtwrap_app::save_project(&dir, &project).map_err(e),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn preview(
    state: tauri::State<'_, State>,
    project_dir: String,
    project: Project,
) -> R<Preview> {
    let (company, dir) = state.guard(&project_dir)?;
    adtwrap_app::preview(
        &state.settings(),
        Some(&company),
        &dir,
        &project,
        &Env::current(),
    )
    .map_err(e)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn build(
    app: AppHandle,
    state: tauri::State<'_, State>,
    project_dir: String,
    note: Option<String>,
    sign_in: Option<SignInDto>,
) -> R<BuildReport> {
    let (company, dir) = writable(&state, &project_dir)?;
    if adtwrap_app::sign::enabled(&company) {
        confirmed(&app, &company, &adtwrap_app::trust::Setting::SIGNING, true).await?;
    }
    let settings = state.settings();
    let mut log = |line: &str| emit_line(&app, "build-log", &project_dir, line);
    let opts = BuildOptions {
        change_note: note.filter(|n| !n.trim().is_empty()),
        sign_in: sign_in.map(|s| adtwrap_app::sign::Login {
            url: s.url,
            user: s.user,
            password: s.password,
        }),
        ..Default::default()
    };
    adtwrap_app::build(&settings, &company, &dir, &opts, &Env::current(), &mut log).map_err(|err| {
        match err {
            adtwrap_app::Error::Invalid(n, diags) => {
                let list: Vec<String> = diags.iter().map(Diagnostic::to_string).collect();
                format!("{n} error(s):\n{}", list.join("\n"))
            }
            other => e(other),
        }
    })
}

// ---------------------------------------------------------------- installers

/// A file dialog owned by the main window, so the window waits for it: a second click on
/// a Browse button does not open a second dialog.
fn file_dialog(app: &AppHandle) -> tauri_plugin_dialog::FileDialogBuilder<tauri::Wry> {
    let d = app.dialog().file();
    match app.get_webview_window("main") {
        Some(w) => d.set_parent(&w),
        None => d,
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn pick_file(
    app: AppHandle,
    state: tauri::State<'_, State>,
    kind: String,
) -> R<Option<String>> {
    let d = file_dialog(&app);
    let d = match kind.as_str() {
        "installer" => d.add_filter(
            "Installers",
            &["msi", "exe", "msix", "msixbundle", "appx", "appxbundle"],
        ),
        "icon" => d.add_filter("Icons", &["png", "ico", "exe", "msi"]),
        "reg" => d.add_filter("Registry files", &["reg"]),
        "prerequisite" => d.add_filter("Offline installers", &["exe", "msi", "appx", "msix"]),
        _ => d,
    };
    match d.blocking_pick_file() {
        Some(f) => {
            let p = f.into_path().map_err(e)?.display().to_string();
            state.hand([p.clone()]);
            Ok(Some(p))
        }
        None => Ok(None),
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn pick_folder(app: AppHandle) -> R<Option<String>> {
    match file_dialog(&app).blocking_pick_folder() {
        Some(f) => Ok(Some(f.into_path().map_err(e)?.display().to_string())),
        None => Ok(None),
    }
}

#[derive(Serialize)]
pub struct InspectView {
    path: String,
    info: adtwrap_inspect::InstallerInfo,
    vendor: String,
    name: String,
    version: String,
    arch: Arch,
    lang: String,
    provenance: adtwrap_inspect::Provenance,
    missing: Vec<String>,
    icon: Option<String>,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn inspect(state: tauri::State<'_, State>, path: String) -> R<InspectView> {
    let p = state.chosen(&path)?;
    let info = adtwrap_inspect::inspect(&p).map_err(e)?;
    let s = adtwrap_inspect::suggest(&info);
    let app = &s.project.app;
    Ok(InspectView {
        path,
        icon: info.icon_png.as_deref().map(png_url),
        vendor: app.vendor.clone(),
        name: app.name.clone(),
        version: app.version.clone(),
        arch: app.arch,
        lang: app.lang.clone(),
        provenance: s.provenance,
        missing: s.missing,
        info,
    })
}

#[derive(Deserialize)]
pub struct NewReq {
    installer: Option<String>,
    vendor: String,
    name: String,
    version: String,
    arch: Arch,
    lang: String,
    template: Option<String>,
    #[serde(default)]
    install_as: Option<InstallAs>,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn new_package(state: tauri::State<'_, State>, req: NewReq) -> R<NewPackage> {
    let company = state.active()?;
    let personal = state.settings().package_defaults;
    let some = |s: String| Some(s).filter(|s| !s.trim().is_empty());
    let installer = match req.installer.as_deref().filter(|s| !s.is_empty()) {
        Some(p) => Some(state.chosen(p)?),
        None => None,
    };
    // An installer winget downloaded brings its manifest.
    let from_winget = installer.as_ref().and_then(|p| {
        state
            .winget
            .lock()
            .expect("winget lock")
            .iter()
            .find(|d| d.installer == *p)
            .cloned()
    });
    let new = NewRequest {
        installer,
        vendor: some(req.vendor),
        name: some(req.name),
        version: some(req.version),
        arch: Some(req.arch),
        lang: some(req.lang),
        template: req.template.filter(|t| t != "builtin" && !t.is_empty()),
        install_as: req.install_as,
        personal,
    };
    match from_winget {
        Some(d) => {
            blocking(move || {
                adtwrap_app::winget::from_download(&company, &d, new, &Env::current()).map_err(e)
            })
            .await
        }
        None => adtwrap_app::new_package(&company, &new, &Env::current()).map_err(e),
    }
}

/// Packages in the winget source matching `query`.
#[tauri::command(rename_all = "snake_case")]
pub async fn winget_search(query: String) -> R<Vec<adtwrap_app::winget::Hit>> {
    blocking(move || adtwrap_app::winget::search(&query).map_err(e)).await
}

/// The versions of a WinGet package, newest first.
#[tauri::command(rename_all = "snake_case")]
pub async fn winget_versions(id: String) -> R<Vec<String>> {
    blocking(move || adtwrap_app::winget::versions(&id).map_err(e)).await
}

/// What [`winget_download`] answers: the installer, as a file the packager chose, and the
/// manifest's values.
#[derive(Serialize)]
pub struct WingetDownloaded {
    path: String,
    manifest: adtwrap_app::winget::Manifest,
}

/// Downloads a WinGet package's installer into a folder of its own; the window then reads
/// it as an installer the packager chose.
#[tauri::command(rename_all = "snake_case")]
pub async fn winget_download(
    state: tauri::State<'_, State>,
    id: String,
    version: Option<String>,
    arch: Option<Arch>,
    installer_type: Option<String>,
) -> R<WingetDownloaded> {
    let d = blocking(move || {
        let dir = adtwrap_app::winget::download_dir().map_err(e)?;
        adtwrap_app::winget::download(
            &id,
            version.as_deref().filter(|v| !v.is_empty()),
            arch,
            installer_type.as_deref(),
            &dir,
        )
        .map_err(|err| {
            let _ = std::fs::remove_dir_all(&dir);
            e(err)
        })
    })
    .await?;
    let path = d.installer.display().to_string();
    state.hand([path.clone()]);
    let manifest = d.manifest.clone();
    {
        let mut kept = state.winget.lock().expect("winget lock");
        kept.push(d);
        let over = kept.len().saturating_sub(8);
        kept.drain(..over);
    }
    Ok(WingetDownloaded { path, manifest })
}

#[tauri::command(rename_all = "snake_case")]
pub async fn new_version(
    state: tauri::State<'_, State>,
    project_dir: String,
    version: String,
    installer: Option<String>,
) -> R<(String, Vec<String>)> {
    let (company, dir) = state.guard(&project_dir)?;
    let installer = match installer.as_deref().filter(|s| !s.is_empty()) {
        Some(p) => Some(state.chosen(p)?),
        None => None,
    };
    let (next, notes) =
        adtwrap_app::new_version(&company, &dir, version.trim(), installer.as_deref())
            .map_err(e)?;
    Ok((display(&next), notes))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn import_installer(
    state: tauri::State<'_, State>,
    project_dir: String,
    installer: String,
) -> R<Vec<String>> {
    let (_, dir) = writable(&state, &project_dir)?;
    adtwrap_app::import_installer(&dir, &state.chosen(&installer)?).map_err(e)
}

/// Reads one more installer into the package as a variant of its own.
#[tauri::command(rename_all = "snake_case")]
pub async fn import_variant(
    state: tauri::State<'_, State>,
    project_dir: String,
    installer: String,
) -> R<Vec<String>> {
    let (_, dir) = writable(&state, &project_dir)?;
    adtwrap_app::import_variant(&dir, &state.chosen(&installer)?).map_err(e)
}

/// Copies an offline installer into `Files\Prereqs` and adds it as a prerequisite.
#[tauri::command(rename_all = "snake_case")]
pub async fn add_prerequisite(
    state: tauri::State<'_, State>,
    project_dir: String,
    installer: String,
    variant: Option<String>,
) -> R<Vec<String>> {
    let (_, dir) = writable(&state, &project_dir)?;
    adtwrap_app::prereq::add_prerequisite(&dir, &state.chosen(&installer)?, variant.as_deref())
        .map_err(e)
}

/// Replaces `Assets\AppIcon.png` from a PNG or an ICO, or from the icon inside an EXE or
/// MSI.
#[tauri::command(rename_all = "snake_case")]
pub async fn set_icon(
    state: tauri::State<'_, State>,
    project_dir: String,
    source: String,
) -> R<String> {
    let (_, dir) = writable(&state, &project_dir)?;
    let src = state.chosen(&source)?;
    let png = match src
        .extension()
        .and_then(|x| x.to_str())
        .map(str::to_ascii_lowercase)
    {
        Some(x) if x == "png" => std::fs::read(&src).map_err(e)?,
        Some(x) if x == "ico" => adtwrap_inspect::ico_to_png(&std::fs::read(&src).map_err(e)?)
            .ok_or("No image could be read from that icon")?,
        _ => adtwrap_inspect::inspect(&src)
            .map_err(e)?
            .icon_png
            .ok_or("No icon could be read from that file")?,
    };
    let dest = dir.join(adtwrap_core::ASSETS_DIR).join("AppIcon.png");
    // Others can write in the folder: no link in it is followed.
    let inside = adtwrap_core::Inside::new(dir.parent().unwrap_or(&dir));
    inside
        .create_dir_all(dest.parent().expect("has a parent"))
        .and_then(|()| inside.write(&dest, &png))
        .map_err(e)?;
    Ok(png_url(&png))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn notes_save(
    state: tauri::State<'_, State>,
    project_dir: String,
    text: String,
) -> R<()> {
    let (company, dir) = writable(&state, &project_dir)?;
    let p = state.package(&company, &dir, &project_dir)?;
    let inside = p.inside();
    inside.create_dir_all(&p.documentation()).map_err(e)?;
    inside
        .write(
            &p.documentation().join(adtwrap_workspace::package::NOTES),
            text.as_bytes(),
        )
        .map_err(e)
}

// ---------------------------------------------------------------- catalog and tools

/// The commands the package open (or, with none open, the company in use) can use as
/// steps: the toolkit's and the functions of the extension module it gets.
fn catalog_here(state: &State) -> Catalog {
    let settings = state.settings();
    let Ok(company) = state.active() else {
        return adtwrap_catalog::get_or_latest(&settings.psadt.default_version).clone();
    };
    let open = state.open.lock().expect("open lock").clone();
    let project = open.and_then(|dir| ProjectDir::open(&dir).ok().map(|pd| pd.project));
    adtwrap_app::catalog_for(&settings, &company, project.as_ref())
}

/// The switches the installer framework `framework` (its name, as the source record keeps
/// it, or its id) takes besides the silent ones; none for an unknown one.
#[tauri::command(rename_all = "snake_case")]
pub fn framework_options(framework: String) -> Vec<&'static adtwrap_inspect::FrameworkOption> {
    adtwrap_inspect::framework_by_name(&framework)
        .map(|f| f.options.iter().collect())
        .unwrap_or_default()
}

/// What adtwrap can have the framework's setup do in Windows Sandbox: unpack what it
/// carries, record an answer file.
#[derive(Serialize)]
pub struct FrameworkTools {
    extract: bool,
    record: bool,
}

#[tauri::command(rename_all = "snake_case")]
pub fn framework_tools(framework: String) -> FrameworkTools {
    let f = adtwrap_inspect::framework_by_name(&framework);
    FrameworkTools {
        extract: f.is_some_and(|f| !f.extract.is_empty()),
        record: f.is_some_and(|f| f.record.is_some()),
    }
}

/// `args` with the framework's option `option` set to `value` (empty takes it out).
#[tauri::command(rename_all = "snake_case")]
pub fn framework_args(framework: String, option: String, args: String, value: String) -> R<String> {
    let f = adtwrap_inspect::framework_by_name(&framework)
        .ok_or_else(|| format!("adtwrap does not know the installer framework {framework}"))?;
    let o = f
        .options
        .iter()
        .find(|o| o.id == option)
        .ok_or_else(|| format!("{} has no option {option}", f.name))?;
    Ok(adtwrap_inspect::with_option(&args, o, &value))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn catalog(state: tauri::State<'_, State>) -> R<Catalog> {
    Ok(catalog_here(&state))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn complete(
    state: tauri::State<'_, State>,
    line: String,
    col: usize,
    files: Vec<String>,
) -> R<Vec<adtwrap_catalog::Completion>> {
    let cat = catalog_here(&state);
    Ok(adtwrap_catalog::complete(&cat, &line, col, &files))
}

fn explorer() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("explorer.exe")
}

/// `taskkill.exe` by its full path, never one found next to adtwrap.
fn taskkill() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join(r"System32\taskkill.exe")
}

#[tauri::command(rename_all = "snake_case")]
pub async fn show_in_explorer(state: tauri::State<'_, State>, path: String) -> R<()> {
    let (_, p) = state.guard(&path)?;
    reveal(&p)
}

/// Shows `p` in Explorer: a folder opened, a file selected in its folder.
fn reveal(p: &Path) -> R<()> {
    let mut cmd = std::process::Command::new(explorer());
    if p.is_dir() {
        cmd.arg(display(p));
    } else {
        // Explorer reads `/select,"C:\a b\f"` but not the whole argument quoted, which is
        // what `arg` does with a space in the path; a path cannot hold a `"`.
        #[cfg(windows)]
        std::os::windows::process::CommandExt::raw_arg(
            &mut cmd,
            format!("/select,\"{}\"", display(p)),
        );
        #[cfg(not(windows))]
        cmd.arg(format!("/select,{}", display(p)));
    }
    cmd.spawn().map(|_| ()).map_err(e)
}

/// Opens a document in its default app. Only document types: Explorer would run anything
/// else, an installer or a script included.
#[tauri::command(rename_all = "snake_case")]
pub async fn open_default(state: tauri::State<'_, State>, path: String) -> R<()> {
    let (_, p) = state.guard(&path)?;
    let ext = p
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    const DOCS: &[&str] = &[
        "md", "txt", "log", "json", "csv", "png", "jpg", "jpeg", "gif", "pdf", "docx", "xlsx",
    ];
    if !p.is_file() || !DOCS.contains(&ext.as_str()) {
        return Err(format!(
            "adtwrap only opens documents ({})",
            DOCS.join(", ")
        ));
    }
    std::process::Command::new(explorer())
        .arg(display(&p))
        .spawn()
        .map(|_| ())
        .map_err(e)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn acquire_toolkit(state: tauri::State<'_, State>) -> R<String> {
    let s = state.effective();
    let source = match s.psadt.source {
        adtwrap_workspace::settings::PsadtSource::Auto => adtwrap_psadt::Source::Auto,
        adtwrap_workspace::settings::PsadtSource::LocalModule => adtwrap_psadt::Source::LocalModule,
        adtwrap_workspace::settings::PsadtSource::Download => adtwrap_psadt::Source::Download,
    };
    let t = adtwrap_psadt::acquire(
        &s.psadt.default_version,
        source,
        &adtwrap_app::cache_dir(&s),
        &Env::current().date,
    )
    .map_err(e)?;
    Ok(format!(
        "PSAppDeployToolkit {} from the {}, signed by {}",
        t.version,
        t.source,
        t.signer.as_deref().unwrap_or("unknown")
    ))
}

// ---------------------------------------------------------------- test runs

#[derive(Serialize)]
pub struct TestInfo {
    sandbox: bool,
    runs: Vec<adtwrap_gen::docs::TestRun>,
    /// Other built versions of the app, to install before this one.
    built_versions: Vec<String>,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn test_info(state: tauri::State<'_, State>, project_dir: String) -> R<TestInfo> {
    let (company, dir) = state.guard(&project_dir)?;
    Ok(TestInfo {
        sandbox: adtwrap_runner::sandbox_exe().is_some(),
        runs: adtwrap_app::test_runs(&dir, &company),
        built_versions: adtwrap_app::built_versions(&dir, &company),
    })
}

#[tauri::command(rename_all = "snake_case")]
pub async fn run_test(
    app: AppHandle,
    state: tauri::State<'_, State>,
    project_dir: String,
    opts: adtwrap_app::TestOptions,
) -> R<Vec<adtwrap_gen::docs::TestRun>> {
    let (company, dir) = writable(&state, &project_dir)?;
    let mut log = |line: &str| emit_line(&app, "test-log", &project_dir, line);
    let run = TESTS.start()?;
    adtwrap_app::test(
        &state.settings(),
        &company,
        &dir,
        &opts,
        &Env::current(),
        &run.cancel,
        &mut log,
    )
    .map_err(|err| match e(err) {
        m if m == "cancelled" => "Cancelled; the run was not recorded".to_string(),
        m => match m.strip_prefix("cancelled; ") {
            Some(rest) => format!("Cancelled; {rest}. The run was not recorded"),
            None => m,
        },
    })
}

/// Runs the package's setup in Windows Sandbox to unpack the MSI it carries or record an
/// InstallShield answer file (`which`: `extract` or `record`); what comes back goes into
/// Files. One sandbox at a time, with the tests, and Cancel reaches it as it reaches a test.
#[tauri::command(rename_all = "snake_case")]
pub async fn sandbox_tool(
    app: AppHandle,
    state: tauri::State<'_, State>,
    project_dir: String,
    which: adtwrap_app::tools::SandboxTool,
) -> R<adtwrap_app::tools::ToolOutcome> {
    let (company, dir) = writable(&state, &project_dir)?;
    let mut log = |line: &str| emit_line(&app, "test-log", &project_dir, line);
    let run = TESTS.start()?;
    adtwrap_app::tools::sandbox_tool(
        &state.settings(),
        &company,
        &dir,
        which,
        &run.cancel,
        &mut log,
    )
    .map_err(e)
}

/// The long operations of one kind (test runs, publishes, sign-ins), one at a time and each
/// with a stop flag of its own: a Cancel reaches the run under way and no other, and never
/// one that starts later.
struct Runs {
    /// What a run is, as the start of a sentence.
    what: &'static str,
    now: Mutex<Option<Arc<AtomicBool>>>,
}

impl Runs {
    const fn new(what: &'static str) -> Self {
        Self {
            what,
            now: Mutex::new(None),
        }
    }

    /// Starts a run, which lasts until the [`Run`] is dropped; refused while another of
    /// the kind is under way.
    fn start(&'static self) -> R<Run> {
        let mut now = self.now.lock().expect("runs lock");
        if now.is_some() {
            return Err(format!(
                "{} is already under way; wait for it, or cancel it where it was started",
                self.what
            ));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *now = Some(cancel.clone());
        Ok(Run { runs: self, cancel })
    }

    /// Asks the run under way to stop; nothing when there is none.
    fn cancel(&self) {
        if let Some(cancel) = self.now.lock().expect("runs lock").as_ref() {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// One run of [`Runs`]; dropping it makes room for the next.
struct Run {
    runs: &'static Runs,
    /// Set when the run was asked to stop.
    cancel: Arc<AtomicBool>,
}

impl Drop for Run {
    fn drop(&mut self) {
        *self.runs.now.lock().expect("runs lock") = None;
    }
}

/// Test runs (in Windows Sandbox or on this computer).
static TESTS: Runs = Runs::new("A test run");
/// Runs of `Publish-SCCM.ps1`, dry runs included.
static SCCM_PUBLISHES: Runs = Runs::new("A Configuration Manager publish");

/// Stops the test run (`what` = `test`) or the Configuration Manager publish (`sccm`)
/// under way.
#[tauri::command]
pub fn cancel_run(what: String) {
    match what.as_str() {
        "test" => TESTS.cancel(),
        "sccm" => SCCM_PUBLISHES.cancel(),
        _ => {}
    }
}

/// The running Windows Sandbox session, if any.
#[tauri::command(rename_all = "snake_case")]
pub fn session_status(state: tauri::State<'_, State>) -> Option<adtwrap_app::SessionStatus> {
    adtwrap_app::session_status(&state.settings())
}

/// Starts a session for the open package: the sandbox opens and stays open between steps.
#[tauri::command(rename_all = "snake_case")]
pub async fn session_start(
    app: AppHandle,
    state: tauri::State<'_, State>,
    project_dir: String,
    opts: adtwrap_app::SessionOptions,
) -> R<adtwrap_app::SessionStatus> {
    let (company, dir) = writable(&state, &project_dir)?;
    let mut log = |line: &str| emit_line(&app, "test-log", &project_dir, line);
    adtwrap_app::session_start(
        &state.settings(),
        &company,
        &dir,
        &opts,
        &Env::current(),
        &mut log,
    )
    .map_err(e)
}

/// The company and folder of the session's package, which must be the one open for editing.
fn session_package(state: &State) -> R<(Company, PathBuf)> {
    let s =
        adtwrap_app::session_status(&state.settings()).ok_or("No sandbox session is running")?;
    writable(state, &s.session.project_dir.display().to_string()).map_err(|_| {
        format!(
            "The session is for {}; open that package to continue it",
            s.session.package
        )
    })
}

/// Runs one step in the session's sandbox. `project_dir` is the package as the front end
/// names it, for its log lines.
#[tauri::command(rename_all = "snake_case")]
pub async fn session_step(
    app: AppHandle,
    state: tauri::State<'_, State>,
    step: adtwrap_app::SessionStep,
    mode: String,
    project_dir: String,
) -> R<adtwrap_gen::docs::TestRun> {
    let (company, _) = session_package(&state)?;
    let mut log = |line: &str| emit_line(&app, "test-log", &project_dir, line);
    adtwrap_app::session_step(&state.settings(), &company, step, &mode, &mut log).map_err(e)
}

/// Puts the package's current build into the session's sandbox; `project_dir` as for
/// [`session_step`].
#[tauri::command(rename_all = "snake_case")]
pub async fn session_update(
    app: AppHandle,
    state: tauri::State<'_, State>,
    project_dir: String,
) -> R<()> {
    let (company, _) = session_package(&state)?;
    let mut log = |line: &str| emit_line(&app, "test-log", &project_dir, line);
    adtwrap_app::session_update_package(&state.settings(), &company, &mut log).map_err(e)
}

/// Opens the session's sandbox window again.
#[tauri::command(rename_all = "snake_case")]
pub fn session_connect(state: tauri::State<'_, State>) -> R<()> {
    adtwrap_app::session_connect(&state.settings()).map_err(e)
}

/// Closes every open Windows Sandbox: how many, and whether a window is still open.
#[tauri::command(rename_all = "snake_case")]
pub async fn stop_sandboxes(state: tauri::State<'_, State>) -> R<(usize, bool)> {
    let settings = state.settings();
    blocking(move || adtwrap_app::stop_sandboxes(&settings).map_err(e)).await
}

/// Closes the session's sandbox.
#[tauri::command(rename_all = "snake_case")]
pub async fn session_end(state: tauri::State<'_, State>) -> R<()> {
    adtwrap_app::session_end(&state.settings()).map_err(e)
}

/// Adds a footprint pattern to the company's `.adtwrap\footprint-ignore.txt`, for entries
/// that are noise for every package (something Windows itself changes).
#[tauri::command(rename_all = "snake_case")]
pub async fn ignore_for_company(
    state: tauri::State<'_, State>,
    project_dir: String,
    pattern: String,
) -> R<Vec<adtwrap_gen::docs::TestRun>> {
    let (company, dir) = writable(&state, &project_dir)?;
    adtwrap_app::ignore_for_company(&company, &pattern).map_err(e)?;
    adtwrap_app::rejudge_tests(&company, &dir).map_err(e)
}

/// Applies the ignore lists as they are now to the recorded test runs (after "Ignore this").
#[tauri::command(rename_all = "snake_case")]
pub async fn rejudge_tests(
    state: tauri::State<'_, State>,
    project_dir: String,
) -> R<Vec<adtwrap_gen::docs::TestRun>> {
    let (company, dir) = writable(&state, &project_dir)?;
    adtwrap_app::rejudge_tests(&company, &dir).map_err(e)
}

/// What the open package's Upgrade rules would remove on this computer. Reads the registry
/// only.
#[tauri::command(rename_all = "snake_case")]
pub async fn upgrade_preview(project: Project) -> R<Vec<adtwrap_types::preview::RulePreview>> {
    blocking(move || adtwrap_app::upgrade_preview::upgrade_preview(&project, None).map_err(e)).await
}

/// Cleanup the last sandbox uninstall that left something behind suggests.
#[tauri::command(rename_all = "snake_case")]
pub async fn cleanup_suggestions(
    state: tauri::State<'_, State>,
    project_dir: String,
) -> R<adtwrap_app::cleanup::Cleanup> {
    let (company, dir) = state.guard(&project_dir)?;
    let version = state.effective().psadt.default_version.clone();
    adtwrap_app::cleanup::cleanup_suggestions(&company, &dir, &version).map_err(e)
}

/// Uses what the last sandbox test found: detection and the uninstall name.
#[tauri::command(rename_all = "snake_case")]
pub async fn apply_test_findings(
    state: tauri::State<'_, State>,
    project_dir: String,
) -> R<Vec<String>> {
    let (company, dir) = writable(&state, &project_dir)?;
    adtwrap_app::apply_test_findings(&company, &dir).map_err(e)
}

/// Where the review of a package stands, for the Publish step.
#[derive(Serialize)]
pub struct ApprovalView {
    #[serde(flatten)]
    pub state: adtwrap_app::approval::State,
    /// Whether the company requires an approval by someone else before publishing.
    pub required: bool,
    /// Who adtwrap would record as approving: the name and the Windows account.
    pub user: String,
    pub account: String,
    /// Whether that account is one of the company's reviewers.
    pub reviewer: bool,
    /// The build shown, which `approve` gets back, and what to know of it.
    pub about: adtwrap_app::approval::About,
}

fn approval_view(company: &adtwrap_workspace::Company, dir: &Path) -> R<ApprovalView> {
    Ok(ApprovalView {
        // Read before the state: a build made in between is not the one shown.
        about: adtwrap_app::approval::about(company, dir).map_err(e)?,
        reviewer: adtwrap_app::approval::listed(company, &Env::current().account),
        state: adtwrap_app::approval::state(company, dir).map_err(e)?,
        required: adtwrap_app::approval::required(company),
        user: Env::current().user,
        account: Env::current().account,
    })
}

#[tauri::command(rename_all = "snake_case")]
pub async fn approval_state(
    state: tauri::State<'_, State>,
    project_dir: String,
) -> R<ApprovalView> {
    let (company, dir) = state.guard(&project_dir)?;
    approval_view(&company, &dir)
}

/// Approves the current build as the signed-in Windows user, when it is the one the window
/// showed (`manifest_sha256`) and `project` is what the window has open.
#[tauri::command(rename_all = "snake_case")]
pub async fn approve(
    state: tauri::State<'_, State>,
    project_dir: String,
    note: String,
    manifest_sha256: String,
    project: Project,
) -> R<ApprovalView> {
    let (company, dir) = writable(&state, &project_dir)?;
    let settings = state.settings();
    // The build is made again to compare it, which takes a while.
    blocking(move || {
        adtwrap_app::approval::approve(
            &settings,
            &company,
            &dir,
            &note,
            adtwrap_app::approval::Shown {
                manifest_sha256: Some(&manifest_sha256),
                project: Some(&project),
            },
            &Env::current(),
        )
        .map_err(e)?;
        approval_view(&company, &dir)
    })
    .await
}

/// The certificate the signed-in user signs approvals with, made the first time.
#[tauri::command(rename_all = "snake_case")]
pub async fn reviewer_certificate() -> R<adtwrap_app::reviewers::MyCertificate> {
    blocking(|| adtwrap_app::reviewers::my_certificate(&Env::current()).map_err(e)).await
}

/// Adds a reviewer to the list of the company `name`.
#[tauri::command(rename_all = "snake_case")]
pub fn reviewer_add(
    state: tauri::State<'_, State>,
    name: String,
    reviewer: String,
    account: String,
    certificate: String,
) -> R<CompanyView> {
    let company = state.named(&name)?;
    adtwrap_app::reviewers::add(&company, &reviewer, &account, &certificate)
        .map(|c| company_view(&c))
        .map_err(e)
}

/// Takes the reviewer with this certificate off the list of the company `name`.
#[tauri::command(rename_all = "snake_case")]
pub fn reviewer_remove(
    state: tauri::State<'_, State>,
    name: String,
    certificate: String,
) -> R<CompanyView> {
    let company = state.named(&name)?;
    adtwrap_app::reviewers::remove(&company, &certificate)
        .map(|c| company_view(&c))
        .map_err(e)
}

/// Stores the company's PFX password in Windows Credential Manager, or removes it.
#[tauri::command(rename_all = "snake_case")]
pub fn pfx_password(
    state: tauri::State<'_, State>,
    name: String,
    password: Option<String>,
) -> R<()> {
    if state.settings().company(&name).is_none() {
        return Err(format!("No company named {name}"));
    }
    let target = adtwrap_app::sign::pfx_secret(&name);
    match password.filter(|p| !p.is_empty()) {
        Some(p) => adtwrap_workspace::secret::set(&target, &name, &p).map_err(e),
        None => adtwrap_workspace::secret::delete(&target).map_err(e),
    }
}

// ---------------------------------------------------------------- publishing

#[derive(Serialize)]
pub struct PublishInfo {
    /// Whether the build made an Intune package. Its path is not given: anyone who can write
    /// to the share can change that file, and `intune_upload` makes a checked one.
    intunewin: bool,
    /// Whether the build made Publish-SCCM.ps1; its path is not given, for the same reason.
    sccm_script: bool,
    workspaceone: Option<Ws1Files>,
    console: bool,
    /// When the release was built, `yyyy-MM-dd HH:mm` as test runs are dated; none before
    /// the first build.
    built_at: Option<String>,
    /// Whether the project file is unchanged since the release was built; none before the
    /// first build. Saving writes the file only when the project changed.
    release_current: Option<bool>,
    /// What to enter in the Intune admin center, field by field; empty while Intune is
    /// off.
    intune_values: Vec<adtwrap_gen::docs::IntuneValue>,
    /// What Publish-SCCM.ps1 gives the application in Configuration Manager, field by
    /// field; empty while Configuration Manager is off.
    sccm_values: Vec<adtwrap_gen::docs::IntuneValue>,
    /// The console folder the company's settings name for the package, under
    /// Applications; none when it has none or it cannot be used.
    sccm_folder: Option<String>,
    /// The distribution point groups the company's settings name.
    sccm_dp_groups: Vec<String>,
}

/// What a build wrote to `Release\WorkspaceONE` for upload in the UEM console.
#[derive(Serialize)]
pub struct Ws1Files {
    zip: String,
    detect_script: String,
    /// Whether the detection script is the one adtwrap generates for the project now.
    detect_current: bool,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn publish_info(state: tauri::State<'_, State>, project_dir: String) -> R<PublishInfo> {
    let (company, dir) = state.guard(&project_dir)?;
    let p = state.package(&company, &dir, &project_dir)?;
    let intunewin = std::fs::read_dir(p.release_intune()).is_ok_and(|d| {
        d.flatten()
            .any(|e| e.path().extension().is_some_and(|x| x == "intunewin"))
    });
    let script = p.release().join("SCCM").join("Publish-SCCM.ps1");
    let workspaceone = if state.effective().features.workspaceone {
        ws1_files(&p.release_workspaceone(), &dir)
    } else {
        None
    };
    let manifest = p.release_detection().join(index::MANIFEST);
    let built_at = built_at(&p);
    let modified = |f: &Path| std::fs::metadata(f).and_then(|m| m.modified()).ok();
    let release_current = modified(&manifest).map(|built| {
        modified(&p.project().join(adtwrap_types::PROJECT_FILE))
            .is_none_or(|changed| changed <= built)
    });
    let settings = state.effective();
    let intune_values = if settings.features.intune {
        ProjectDir::open(&dir)
            .map(|pd| adtwrap_app::publish::intune_values(&settings, &pd.project))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let sccm_values = if settings.features.sccm {
        ProjectDir::open(&dir)
            .map(|pd| adtwrap_app::publish::sccm_values(&settings, &company, &pd.project))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let sccm_folder = ProjectDir::open(&dir).ok().and_then(|pd| {
        adtwrap_app::publish::sccm_folder(&company, &pd.project)
            .ok()
            .flatten()
    });
    Ok(PublishInfo {
        intunewin,
        sccm_script: script.is_file(),
        workspaceone,
        console: adtwrap_app::publish::console_path().is_some(),
        built_at,
        release_current,
        intune_values,
        sccm_values,
        sccm_folder,
        sccm_dp_groups: company.config.sccm.dp_groups.clone(),
    })
}

/// When the release was built, from its manifest: `2026-12-03 14:02`.
fn built_at(p: &PackagePath) -> Option<String> {
    std::fs::read_to_string(p.release_detection().join(index::MANIFEST))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|m| {
            m.get("built_at")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .map(|t| t.get(..16).unwrap_or(&t).replace('T', " "))
}

/// A file of the preview, by its role and name, to look up in the release.
#[derive(Debug, Deserialize)]
pub struct WantedFile {
    role: String,
    name: String,
}

/// A file as the last build wrote it; `text` is `None` when the release has no such file.
#[derive(Debug, Serialize)]
pub struct BuiltFile {
    role: String,
    name: String,
    text: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct BuiltFiles {
    built_at: Option<String>,
    files: Vec<BuiltFile>,
}

/// The files of the preview as the last build wrote them, without the byte order mark
/// and signature, so the Build step can show what the next build changes. `script` is
/// the toolkit script; the other roles are those of the preview's files.
#[tauri::command(rename_all = "snake_case")]
pub async fn built_files(
    state: tauri::State<'_, State>,
    project_dir: String,
    files: Vec<WantedFile>,
) -> R<BuiltFiles> {
    let (company, dir) = state.guard(&project_dir)?;
    let p = state.package(&company, &dir, &project_dir)?;
    let psadt = p.release_psadt();
    // The only PowerShell script in `dir` whose name ends with `suffix`: the detection
    // script of a build made before the app was renamed.
    let only = |dir: &Path, suffix: &str| -> Option<PathBuf> {
        let mut found = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|f| {
                f.is_file()
                    && f.file_name()
                        .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().ends_with(suffix))
            });
        let first = found.next()?;
        found.next().is_none().then_some(first)
    };
    let out = files
        .into_iter()
        .map(|f| {
            // A plain file name only: nothing outside the release is read.
            let plain = !f.name.is_empty()
                && Path::new(&f.name)
                    .file_name()
                    .is_some_and(|n| n == f.name.as_str());
            let path = match f.role.as_str() {
                "script" => Some(psadt.join("Invoke-AppDeployToolkit.ps1")),
                "config" => Some(psadt.join("Config").join("config.psd1")),
                "strings" => Some(psadt.join("Strings").join("strings.psd1")),
                "readme" => Some(p.documentation().join("README-DEPLOY.md")),
                "per-user" if plain => Some(psadt.join("Files").join(&f.name)),
                "detect" => Some(p.release_detection())
                    .map(|d| d.join(&f.name))
                    .filter(|path| plain && path.is_file())
                    .or_else(|| only(&p.release_detection(), ".ps1")),
                "detect-ws1" => Some(p.release_workspaceone())
                    .map(|d| d.join(&f.name))
                    .filter(|path| plain && path.is_file())
                    .or_else(|| only(&p.release_workspaceone(), "-ws1.ps1")),
                _ => None,
            };
            BuiltFile {
                text: path.and_then(|path| adtwrap_app::built_text(&path)),
                role: f.role,
                name: f.name,
            }
        })
        .collect();
    Ok(BuiltFiles {
        built_at: built_at(&p),
        files: out,
    })
}

/// The application folders of the company's site, read as the user adtwrap runs as.
#[tauri::command(rename_all = "snake_case")]
pub async fn sccm_folders(
    app: AppHandle,
    state: tauri::State<'_, State>,
    project_dir: String,
    kind: Option<adtwrap_app::publish::FolderKind>,
) -> R<Vec<String>> {
    let (company, _) = state.guard(&project_dir)?;
    confirmed(&app, &company, &adtwrap_app::trust::Setting::SITE, false).await?;
    let kind = kind.unwrap_or(adtwrap_app::publish::FolderKind::Applications);
    blocking(move || adtwrap_app::publish::sccm_folders_of(&company, kind).map_err(e)).await
}

/// The Active Directory groups the company's site has discovered, read as the user adtwrap
/// runs as.
#[tauri::command(rename_all = "snake_case")]
pub async fn sccm_ad_groups(
    app: AppHandle,
    state: tauri::State<'_, State>,
    project_dir: String,
) -> R<Vec<String>> {
    let (company, _) = state.guard(&project_dir)?;
    confirmed(&app, &company, &adtwrap_app::trust::Setting::SITE, false).await?;
    blocking(move || adtwrap_app::publish::sccm_ad_groups(&company).map_err(e)).await
}

/// How the package's application stands in the company's site, read as the user adtwrap
/// runs as.
#[tauri::command(rename_all = "snake_case")]
pub async fn sccm_status(
    app: AppHandle,
    state: tauri::State<'_, State>,
    project_dir: String,
) -> R<adtwrap_app::publish::SccmStatus> {
    let (company, dir) = state.guard(&project_dir)?;
    confirmed(&app, &company, &adtwrap_app::trust::Setting::SITE, false).await?;
    let settings = state.effective();
    blocking(move || {
        let pd = ProjectDir::open(&dir).map_err(e)?;
        adtwrap_app::publish::sccm_status(&settings, &company, &pd.project).map_err(e)
    })
    .await
}

/// The collections of the company's site, read as the user adtwrap runs as.
#[tauri::command(rename_all = "snake_case")]
pub async fn sccm_collections(
    app: AppHandle,
    state: tauri::State<'_, State>,
    project_dir: String,
) -> R<Vec<adtwrap_app::publish::SiteCollection>> {
    let (company, _) = state.guard(&project_dir)?;
    confirmed(&app, &company, &adtwrap_app::trust::Setting::SITE, false).await?;
    blocking(move || adtwrap_app::publish::sccm_collections(&company).map_err(e)).await
}

/// The distribution point groups of the company's site, read as the user adtwrap runs as.
#[tauri::command(rename_all = "snake_case")]
pub async fn sccm_dp_groups(
    app: AppHandle,
    state: tauri::State<'_, State>,
    project_dir: String,
) -> R<Vec<String>> {
    let (company, _) = state.guard(&project_dir)?;
    confirmed(&app, &company, &adtwrap_app::trust::Setting::SITE, false).await?;
    blocking(move || adtwrap_app::publish::sccm_dp_groups(&company).map_err(e)).await
}

/// The applications of the company's site, for supersedence, read as the user adtwrap
/// runs as.
#[tauri::command(rename_all = "snake_case")]
pub async fn sccm_applications(
    app: AppHandle,
    state: tauri::State<'_, State>,
    project_dir: String,
) -> R<Vec<adtwrap_app::publish::SiteApplication>> {
    let (company, _) = state.guard(&project_dir)?;
    confirmed(&app, &company, &adtwrap_app::trust::Setting::SITE, false).await?;
    blocking(move || adtwrap_app::publish::sccm_applications(&company).map_err(e)).await
}

/// The zip and the detection script in `Release\WorkspaceONE`; both or none, since half of
/// it is nothing to upload.
fn ws1_files(dir: &Path, project_dir: &Path) -> Option<Ws1Files> {
    let files: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|f| f.is_file())
        .collect();
    let zip = files
        .iter()
        .find(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")))?;
    let detect = files.iter().find(|f| {
        f.file_name()
            .is_some_and(|n| n.to_string_lossy().ends_with("-WS1.ps1"))
    })?;
    let detect_current = ProjectDir::open(project_dir).is_ok_and(|pd| {
        adtwrap_app::publish::ws1_detect_untouched(&pd.project, &Env::current(), detect)
    });
    Some(Ws1Files {
        zip: display(zip),
        detect_script: display(detect),
        detect_current,
    })
}

/// Checks the build and makes the files to upload in the UEM console in a folder of the
/// user's own, which Explorer then shows. Nothing is written in the package.
#[tauri::command(rename_all = "snake_case")]
pub async fn ws1_upload(
    state: tauri::State<'_, State>,
    project_dir: String,
) -> R<adtwrap_app::publish::Ws1Upload> {
    let (company, dir) = state.guard(&project_dir)?;
    let settings = state.effective();
    let up = blocking(move || {
        adtwrap_app::publish::ws1_upload(&settings, &company, &dir, &Env::current()).map_err(e)
    })
    .await?;
    // The files are made and their paths shown, whether or not Explorer opens.
    let _ = reveal(&up.zip);
    Ok(up)
}

/// Checks the build and makes the files for adding the app by hand in the Intune admin
/// center in a folder of the user's own, which Explorer then shows. Nothing is written in
/// the package.
#[tauri::command(rename_all = "snake_case")]
pub async fn intune_upload(
    state: tauri::State<'_, State>,
    project_dir: String,
) -> R<adtwrap_app::publish::IntuneUpload> {
    let (company, dir) = state.guard(&project_dir)?;
    let settings = state.effective();
    let up = blocking(move || {
        adtwrap_app::publish::intune_upload(&settings, &company, &dir, &Env::current()).map_err(e)
    })
    .await?;
    // The files are made and their paths shown, whether or not Explorer opens.
    let _ = reveal(&up.intunewin);
    Ok(up)
}

/// Runs `Release\SCCM\Publish-SCCM.ps1`, with `-WhatIf` unless `what_if` is false.
#[tauri::command(rename_all = "snake_case")]
pub async fn publish_sccm(
    app: AppHandle,
    state: tauri::State<'_, State>,
    project_dir: String,
    what_if: bool,
    folder: Option<String>,
    dp_groups: Option<Vec<String>>,
    no_deployment: Option<bool>,
) -> R<()> {
    // Started before the script is prepared: a Cancel pressed meanwhile still counts.
    let publish = SCCM_PUBLISHES.start()?;
    // A publish records itself in the package; a dry run writes nothing there.
    let (company, dir) = if what_if {
        state.guard(&project_dir)?
    } else {
        writable(&state, &project_dir)?
    };
    let p = state.package(&company, &dir, &project_dir)?;
    confirmed(&app, &company, &adtwrap_app::trust::Setting::PUBLISH, true).await?;
    // Never the copy on the share: a checked one in a folder only this user can write.
    let run = adtwrap_app::publish::sccm_script_to_run(
        &state.settings(),
        &company,
        &p.project(),
        &Env::current(),
    )
    .map_err(e)?;
    let mut cmd = adtwrap_process::powershell_command();
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
    ])
    .arg(&run.script)
    .arg("-Release")
    .arg(&run.release)
    .arg("-Content")
    .arg(&run.content)
    .arg("-Detection")
    .arg(&run.detection);
    // The folder chosen in the window, checked as the company's is; an empty one keeps the
    // application in the Applications root.
    if let Some(f) = folder {
        match adtwrap_gen::sccm::folder_path(&f, "", "")? {
            // Joined with a colon, so a name starting with - is still the value.
            Some(f) => cmd.arg(format!("-Folder:{f}")),
            // `-Folder:` alone would leave the script's own folder; an empty argument does not.
            None => cmd.args(["-Folder", ""]),
        };
    }
    // The groups ticked in the window, as one value; none ticked distributes to none.
    if let Some(groups) = dp_groups {
        match adtwrap_app::publish::dp_group_list(&groups).map_err(e)? {
            list if list.is_empty() => cmd.args(["-DistributionPointGroupList", ""]),
            list => cmd.arg(format!("-DistributionPointGroupList:{list}")),
        };
    }
    if no_deployment == Some(true) {
        cmd.arg("-NoDeployment");
    }
    if what_if {
        cmd.arg("-WhatIf");
    }
    // The console as found now, also when it was installed after adtwrap started.
    if let Some(ui) = adtwrap_app::publish::console_path() {
        cmd.env("SMS_ADMIN_UI_PATH", ui);
    }
    // Kept in the package for later; a dry run of a package open read-only, or a log that
    // cannot be made, goes without one.
    let env = Env::current();
    let log = (!what_if || state.holds(&dir))
        .then(|| adtwrap_app::publish::new_publish_log(&p, "ConfigMgr", what_if, &env))
        .and_then(Result::ok)
        .map(|(path, file)| {
            let log = PublishLog(std::sync::Arc::new(std::sync::Mutex::new(file)));
            log.line(&format!(
                "adtwrap {} of {} to Configuration Manager",
                if what_if { "dry run" } else { "publish" },
                p.dir().display()
            ));
            log.line(&format!("Started {} by {}", env.datetime, env.user));
            (path, log)
        });
    let log_for_run = log.as_ref().map(|(_, l)| l.clone());
    let (app2, dir2) = (app.clone(), project_dir.clone());
    let status = blocking(move || {
        run_streamed(
            cmd,
            &app,
            "publish-log",
            &project_dir,
            &publish.cancel,
            log_for_run,
        )
        .map_err(|err| {
            if err == CANCELLED {
                "Cancelled. What Publish-SCCM.ps1 did before it was stopped stays in \
                     Configuration Manager; look at the application and its content there"
                    .to_string()
            } else {
                err
            }
        })
    })
    .await;
    if let Some((path, l)) = &log {
        l.line(&match &status {
            Ok(s) if s.success() => format!("Finished {}: succeeded", Env::current().datetime),
            Ok(s) => format!(
                "Finished {}: failed with exit code {}",
                Env::current().datetime,
                s.code().unwrap_or(-1)
            ),
            Err(err) => format!("Finished {}: {err}", Env::current().datetime),
        });
        emit_line(
            &app2,
            "publish-log",
            &dir2,
            format!("adtwrap: log saved as {}", path.display()),
        );
    }
    let status = status?;
    if status.success() {
        if !what_if {
            adtwrap_app::publish::record(
                &company,
                &p,
                "Configuration Manager",
                None,
                &Env::current(),
            );
        }
        Ok(())
    } else {
        Err(format!(
            "Publish-SCCM.ps1 failed (exit code {})",
            status.code().unwrap_or(-1)
        ))
    }
}

/// What [`run_streamed`] answers when it was cancelled.
const CANCELLED: &str = "cancelled";

/// Runs `cmd`, sending every line it writes (output and errors) to `event` as it comes,
/// tagged with `project_dir`. Setting `cancel` stops it and its child processes.
fn run_streamed(
    mut cmd: std::process::Command,
    app: &AppHandle,
    event: &'static str,
    project_dir: &str,
    cancel: &AtomicBool,
    log: Option<PublishLog>,
) -> R<std::process::ExitStatus> {
    use std::process::Stdio;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(e)?;
    // In a job of its own: stopping it stops what it started as well, wherever in the
    // process tree that ended up, and none of it outlives this window.
    let job = adtwrap_process::Job::around(&child);
    let readers = [
        pipe_lines(child.stdout.take(), app, event, project_dir, log.clone()),
        pipe_lines(child.stderr.take(), app, event, project_dir, log.clone()),
    ];
    let status = loop {
        if let Some(s) = child.try_wait().map_err(e)? {
            break s;
        }
        if cancel.load(Ordering::Relaxed) {
            // Everything the script started: a copy it made would keep going otherwise.
            match &job {
                Ok(job) => job.kill(),
                // Without a job, the process tree as `taskkill` finds it.
                Err(_) => {
                    let _ = adtwrap_process::hidden(std::process::Command::new(taskkill()).args([
                        "/T",
                        "/F",
                        "/PID",
                        &child.id().to_string(),
                    ]))
                    .output();
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            // The readers are left to end with the pipes; a process that still holds one
            // must not keep this call waiting.
            return Err(CANCELLED.into());
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    };
    for r in readers.into_iter().flatten() {
        let _ = r.join();
    }
    Ok(status)
}

/// Reads `from` line by line on a thread of its own, emitting each line that is not blank.
fn pipe_lines(
    from: Option<impl std::io::Read + Send + 'static>,
    app: &AppHandle,
    event: &'static str,
    project_dir: &str,
    log: Option<PublishLog>,
) -> Option<std::thread::JoinHandle<()>> {
    use std::io::{BufRead, Read};
    /// A line longer than this arrives in pieces, so output without line ends cannot
    /// grow the buffer without limit.
    const LONGEST: u64 = 64 * 1024;
    let from = from?;
    let (app, project_dir) = (app.clone(), project_dir.to_string());
    Some(std::thread::spawn(move || {
        let mut r = std::io::BufReader::new(from);
        let mut buf = Vec::new();
        while r
            .by_ref()
            .take(LONGEST)
            .read_until(b'\n', &mut buf)
            .is_ok_and(|n| n > 0)
        {
            let line = adtwrap_process::text(&buf);
            let line = line.trim_end();
            if !line.trim().is_empty() {
                emit_line(&app, event, &project_dir, line);
                if let Some(log) = &log {
                    log.line(line);
                }
            }
            buf.clear();
        }
    }))
}

/// A publish log in the package's `Documentation\PublishLogs`, written line by line as the
/// lines come in, from both pipes. Failing to write it never fails the publish.
#[derive(Clone)]
struct PublishLog(std::sync::Arc<std::sync::Mutex<std::fs::File>>);

impl PublishLog {
    fn line(&self, text: &str) {
        use std::io::Write;
        if let Ok(mut f) = self.0.lock() {
            let _ = writeln!(f, "{text}\r");
        }
    }
}

/// Intune sign-ins, from the Publish step or from Settings.
static SIGN_INS: Runs = Runs::new("An Intune sign-in");
/// Intune publishes, each with the sign-in it starts.
static INTUNE_PUBLISHES: Runs = Runs::new("An Intune publish");

/// Runs blocking Intune work off the async runtime's threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> R<T> + Send + 'static) -> R<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(e)?
}

/// Intune for the package's company: whether it can be used, and who is signed in.
#[derive(Serialize)]
pub struct IntuneStatus {
    /// Why Intune cannot be published to yet (tenant or app registration missing).
    problem: Option<String>,
    account: Option<String>,
    /// The earlier version this one would supersede.
    previous: Option<adtwrap_app::intune::Previous>,
    /// The Intune app this version was published as, if it was.
    published: Option<String>,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn intune_status(state: tauri::State<'_, State>, project_dir: String) -> R<IntuneStatus> {
    let (company, dir) = state.guard(&project_dir)?;
    let p = state.package(&company, &dir, &project_dir)?;
    let problem = adtwrap_app::intune::client(&company).err().map(e);
    Ok(IntuneStatus {
        account: problem
            .is_none()
            .then(|| adtwrap_app::intune::account(&company))
            .flatten(),
        problem,
        previous: adtwrap_app::intune::previous(&p),
        published: index::published(&p)
            .into_iter()
            .rev()
            .find(|x| x.to == adtwrap_app::intune::INTUNE)
            .and_then(|x| x.id),
    })
}

#[tauri::command(rename_all = "snake_case")]
pub async fn intune_sign_in(
    state: tauri::State<'_, State>,
    project_dir: String,
) -> R<Option<String>> {
    let (company, _) = state.guard(&project_dir)?;
    let run = SIGN_INS.start()?;
    blocking(move || adtwrap_app::intune::sign_in(&company, &run.cancel).map_err(e)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn intune_sign_out(state: tauri::State<'_, State>, project_dir: String) -> R<()> {
    let (company, _) = state.guard(&project_dir)?;
    adtwrap_app::intune::sign_out(&company).map_err(e)
}

/// Intune for a registered company, for Settings: whether it can be used, and who is
/// signed in.
#[derive(Serialize)]
pub struct IntuneSignIn {
    problem: Option<String>,
    account: Option<String>,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn intune_company_status(
    state: tauri::State<'_, State>,
    name: String,
) -> R<IntuneSignIn> {
    let company = state.named(&name)?;
    let problem = adtwrap_app::intune::client(&company).err().map(e);
    Ok(IntuneSignIn {
        account: problem
            .is_none()
            .then(|| adtwrap_app::intune::account(&company))
            .flatten(),
        problem,
    })
}

#[tauri::command(rename_all = "snake_case")]
pub async fn intune_company_sign_in(
    state: tauri::State<'_, State>,
    name: String,
) -> R<Option<String>> {
    let company = state.named(&name)?;
    let run = SIGN_INS.start()?;
    blocking(move || adtwrap_app::intune::sign_in(&company, &run.cancel).map_err(e)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn intune_company_sign_out(state: tauri::State<'_, State>, name: String) -> R<()> {
    let company = state.named(&name)?;
    adtwrap_app::intune::sign_out(&company).map_err(e)
}

/// Opens an Intune app in the admin center in the default browser.
#[tauri::command(rename_all = "snake_case")]
pub fn open_intune_app(app_id: String) -> R<()> {
    if app_id.is_empty() || !app_id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return Err("Not an Intune app id".into());
    }
    adtwrap_intune::auth::open_browser(&adtwrap_intune::graph::admin_center_url(&app_id)).map_err(e)
}

/// Opens a link from the script editors (Ctrl+click, or one in the help PowerShell Editor
/// Services shows) in the default browser. Only https addresses with a host are opened;
/// anything else is refused, so a link in a script cannot start a program or open a file.
#[tauri::command]
pub fn open_link(url: String) -> R<()> {
    let parsed = tauri::Url::parse(&url).map_err(|_| format!("Not a web address: {url}"))?;
    if parsed.scheme() != "https" || parsed.host_str().is_none_or(str::is_empty) {
        return Err(format!(
            "Only https addresses are opened from the editor, not {url}"
        ));
    }
    adtwrap_intune::auth::open_browser(parsed.as_str()).map_err(e)
}

/// Stops the Intune sign-in (`what` = `sign_in`) or publish (`publish`) under way.
#[tauri::command]
pub fn intune_cancel(what: String) {
    match what.as_str() {
        "sign_in" => SIGN_INS.cancel(),
        _ => INTUNE_PUBLISHES.cancel(),
    }
}

#[derive(Serialize)]
pub struct IntuneOutcome {
    app_id: String,
    url: String,
    superseded: Option<adtwrap_app::intune::Previous>,
    warnings: Vec<String>,
}

#[derive(Clone, Serialize)]
struct UploadProgress {
    done: u64,
    total: u64,
}

/// Publishes the package to Intune, signing in first when there is no sign-in that works.
/// Lines go to `publish-log`, upload progress to `intune-progress`.
#[tauri::command(rename_all = "snake_case")]
pub async fn publish_intune(
    app: AppHandle,
    state: tauri::State<'_, State>,
    project_dir: String,
    supersede: String,
) -> R<IntuneOutcome> {
    use adtwrap_app::intune::{self, Supersede};
    use adtwrap_intune::graph::Progress;
    let (company, dir) = writable(&state, &project_dir)?;
    let settings = state.settings();
    let run = INTUNE_PUBLISHES.start()?;
    let supersede = match supersede.as_str() {
        "replace" => Supersede::Replace,
        "none" => Supersede::Off,
        _ => Supersede::Update,
    };
    let out = blocking(move || {
        let log = |line: String| emit_line(&app, "publish-log", &project_dir, line);
        // Signed in before the long check and pack; the token is fetched after them.
        if intune::account(&company).is_none() {
            intune::sign_in_noting(&company, &run.cancel, &|| {
                log("Sign in to Intune in the browser that opened".into())
            })
            .map_err(e)?;
        }
        let mut token = || {
            intune::access_token(&company)?.ok_or_else(|| {
                adtwrap_app::Error::Other(
                    "The Intune sign-in no longer works; sign in again".into(),
                )
            })
        };
        let mut progress = |p: Progress| match p {
            Progress::Step(s) => log(s),
            Progress::Warning(w) => log(format!("Warning: {w}")),
            Progress::Uploaded { done, total } => {
                let _ = app.emit("intune-progress", UploadProgress { done, total });
            }
        };
        intune::publish(
            &settings,
            &company,
            &dir,
            &Env::current(),
            &mut token,
            supersede,
            &run.cancel,
            &mut progress,
        )
        .map_err(e)
    })
    .await?;
    Ok(IntuneOutcome {
        app_id: out.app_id,
        url: out.url,
        superseded: out.superseded,
        warnings: out.warnings,
    })
}

// ---------------------------------------------------------------- snippets and script builder

#[derive(Serialize)]
pub struct Snippets {
    snippets: Vec<adtwrap_gen::snippets::Snippet>,
    problems: Vec<String>,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn snippets(state: tauri::State<'_, State>) -> R<Snippets> {
    let company = state.active().ok();
    let (snippets, problems) = adtwrap_app::snippets(company.as_ref());
    Ok(Snippets { snippets, problems })
}

/// A `.reg` file as PowerShell, and with the mode `per-user` its HKCU part as values for
/// the per-user part.
#[derive(Serialize)]
pub struct RegImport {
    script: String,
    per_user: Vec<adtwrap_types::PerUserValue>,
}

/// Turns a `.reg` file the packager picked into PowerShell. `mode` says where the HKCU
/// keys go: `all-users` (every profile now, for a package running as SYSTEM),
/// `current-user` (plain HKCU, for a package running as the user) or `per-user` (values
/// for Active Setup, returned apart from the script).
#[tauri::command(rename_all = "snake_case")]
pub async fn reg_to_powershell(
    state: tauri::State<'_, State>,
    path: String,
    mode: String,
) -> R<RegImport> {
    use adtwrap_gen::reg::UserKeys;
    let user_keys = match mode.as_str() {
        "all-users" => UserKeys::AllUsers,
        "current-user" => UserKeys::CurrentUser,
        "per-user" => UserKeys::PerUser,
        other => return Err(format!("Unknown .reg import mode `{other}`")),
    };
    let p = state.chosen(&path)?;
    if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("reg")) {
        return Err("Pick a .reg file".into());
    }
    let meta = std::fs::metadata(&p).map_err(e)?;
    if meta.len() > 8 * 1024 * 1024 {
        return Err("The .reg file is larger than 8 MB".into());
    }
    let text = adtwrap_gen::reg::decode(&std::fs::read(&p).map_err(e)?, adtwrap_process::ansi_text);
    let c = adtwrap_gen::reg::convert(&text, user_keys).map_err(|err| format!("{path}: {err}"))?;
    Ok(RegImport {
        script: c.script,
        per_user: c.per_user,
    })
}

// ---------------------------------------------------------------- per user

/// The detection rules that find this version's Active Setup entry.
#[tauri::command(rename_all = "snake_case")]
pub fn per_user_detection(project: Project) -> Vec<adtwrap_types::DetectionRule> {
    adtwrap_gen::per_user::detection_rules(&project)
}

/// The folder of a package that `folder` names: `files` (Files), `support-files`
/// (SupportFiles) or `per-user` (SupportFiles\PerUser).
fn package_folder(dir: &Path, folder: &str) -> R<PathBuf> {
    let pd = ProjectDir::open(dir).map_err(e)?;
    match folder {
        "files" => Ok(pd.files_dir()),
        "support-files" => Ok(pd.support_files_dir()),
        "per-user" => Ok(pd.support_files_dir().join("PerUser")),
        // Beside the Project folder: Documentation\test-logs.
        "test-logs" => Ok(pd
            .root
            .parent()
            .unwrap_or(&pd.root)
            .join(adtwrap_workspace::package::DOCUMENTATION)
            .join(adtwrap_app::test::TEST_LOGS)),
        other => Err(format!("Unknown package folder `{other}`")),
    }
}

/// The files in a package folder (see [`package_folder`]), relative to it, sorted.
#[tauri::command(rename_all = "snake_case")]
pub async fn package_folder_files(
    state: tauri::State<'_, State>,
    project_dir: String,
    folder: String,
) -> R<Vec<String>> {
    let (_, dir) = state.guard(&project_dir)?;
    let root = package_folder(&dir, &folder)?;
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out);
            } else if !adtwrap_core::is_housekeeping(&path)
                && let Ok(rel) = path.strip_prefix(base)
            {
                out.push(rel.to_string_lossy().replace('/', "\\"));
            }
        }
    }
    let mut out = Vec::new();
    walk(&root, &root, &mut out);
    out.sort_by_key(|f| f.to_ascii_lowercase());
    Ok(out)
}

/// Opens a package folder (see [`package_folder`]) in Explorer, made first when missing,
/// which needs the package open for editing.
#[tauri::command(rename_all = "snake_case")]
pub async fn open_package_folder(
    state: tauri::State<'_, State>,
    project_dir: String,
    folder: String,
) -> R<()> {
    let (_, dir) = state.guard(&project_dir)?;
    let root = package_folder(&dir, &folder)?;
    if !root.is_dir() {
        writable(&state, &project_dir)?;
        std::fs::create_dir_all(&root).map_err(e)?;
    }
    std::process::Command::new(explorer())
        .arg(display(&root))
        .spawn()
        .map(|_| ())
        .map_err(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    static RUNS: Runs = Runs::new("A run");

    #[test]
    fn only_a_path_under_a_company_root_is_inside_it() {
        let roots = [Path::new(r"\\server\share\Pkg"), Path::new(r"C:\Pkg")];
        let inside = |p: &str| lexically_inside(p, roots);
        assert!(inside(
            r"\\server\share\Pkg\Vendor\App\1.0\Project\Files\a.msi"
        ));
        assert!(inside(r"\\SERVER\Share\pkg\x.msi"));
        assert!(inside(r"C:\Pkg\x.png"));
        assert!(!inside(r"C:\Pkg"));
        assert!(!inside(r"C:\Pkg2\x.msi"));
        assert!(!inside(r"C:\Pkg\..\Windows\win.ini"));
        // A `.` inside a path is no step anywhere: still the same file under the root.
        assert!(inside(r"C:\Pkg\.\x.msi"));
        assert!(!inside(r"\\attacker\share\x.msi"));
        assert!(!inside(r"\\?\UNC\attacker\share\x.msi"));
        assert!(!inside(r"Pkg\x.msi"));
        assert!(!inside(r"C:Pkg\x.msi"));
    }

    #[cfg(windows)]
    #[test]
    fn the_link_that_leads_a_package_away_is_named() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Labb");
        let version = root.join("Vendor").join("App").join("1.0");
        let project = version.join("Project");
        std::fs::create_dir_all(&project).unwrap();
        let path = project.to_str().unwrap();
        let find = |path: &str| link_below(path, [root.as_path()]);
        assert_eq!(find(path), None);
        let elsewhere = tmp.path().join("elsewhere");
        for linked in [&project, &version, &root.join("Vendor")] {
            std::fs::rename(linked, &elsewhere).unwrap();
            let made = std::process::Command::new("cmd.exe")
                .args(["/c", "mklink", "/J"])
                .arg(linked)
                .arg(&elsewhere)
                .output()
                .unwrap();
            assert!(made.status.success());
            assert_eq!(find(path).as_ref(), Some(linked));
            // Only what lies below a company folder is looked at.
            assert_eq!(link_below(path, [tmp.path().join("Other").as_path()]), None);
            std::fs::remove_dir(linked).unwrap();
            std::fs::rename(&elsewhere, linked).unwrap();
        }
    }

    #[test]
    fn a_cancel_reaches_the_run_under_way_and_no_other() {
        // Nothing runs: the cancel is for nobody, and the next run does not inherit it.
        RUNS.cancel();
        let first = RUNS.start().expect("nothing else runs");
        assert!(!first.cancel.load(Ordering::Relaxed));

        // A second one is refused, and leaves the first as it was.
        let refused = RUNS.start().err().expect("one at a time");
        assert!(
            refused.starts_with("A run is already under way"),
            "{refused}"
        );
        RUNS.cancel();
        assert!(first.cancel.load(Ordering::Relaxed));

        // The run after it starts clean.
        drop(first);
        let second = RUNS.start().expect("the first one ended");
        assert!(!second.cancel.load(Ordering::Relaxed));
    }
}
