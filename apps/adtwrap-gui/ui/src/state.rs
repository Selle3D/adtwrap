//! The window's state and the actions that change it.

use std::sync::Arc;
use std::time::Duration;

use adtwrap_types::{Catalog, Project, Severity};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use crate::api;
use crate::dto::*;
use crate::files;
use crate::linediff::{self, Hunk};

/// How long a changed line stays marked in the script pane; the CSS fade takes 2 s.
const FLASH_MS: u64 = 2200;
/// A change larger than this (in new lines) is not marked: it is no longer "the line
/// that changed". Neither is one that covers more than half the file.
const FLASH_MAX_LINES: usize = 60;

/// Why the preview is rendered again; it decides whether the change is marked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refresh {
    /// The form changed the project. The keys (as `validate.rs` names them, e.g.
    /// `deployment.deploy_mode`) say which fields, when the widget knows.
    Edit(Vec<String>),
    /// Something outside the form rewrote the project: an installer import, the test
    /// findings, a build. The change is found by diffing.
    External,
    /// A package was opened or the toolkit fetched: everything is new, nothing is marked.
    Open,
}

/// What the preview pane marks after a refresh. Set right before the preview so the
/// render and the mark land together; cleared after [`FLASH_MS`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Flash {
    pub generation: u64,
    /// The changed lines of each file that has any, by role (`script`, `detect`, ...).
    /// Line numbers count lines of that file only.
    pub files: Vec<(String, Vec<Hunk>)>,
    /// The template changed: the pane says so instead of marking every line.
    pub template_changed: bool,
}

impl Flash {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && !self.template_changed
    }

    /// The marks in the file `role`.
    pub fn hunks(&self, role: &str) -> &[Hunk] {
        self.files
            .iter()
            .find(|(r, _)| r == role)
            .map_or(&[], |(_, h)| h.as_slice())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Start,
    Editor,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    General,
    Source,
    Actions,
    Detection,
    Upgrade,
    Behaviour,
    PerUser,
    Configuration,
    Documentation,
    Build,
    Publish,
}

impl Step {
    pub const ALL: [Step; 11] = [
        Step::General,
        Step::Source,
        Step::Actions,
        Step::Detection,
        Step::Upgrade,
        Step::Behaviour,
        Step::PerUser,
        Step::Configuration,
        Step::Documentation,
        Step::Build,
        Step::Publish,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Step::General => "General",
            Step::Source => "Source",
            Step::Actions => "Actions",
            Step::Detection => "Detection",
            Step::Upgrade => "Upgrade",
            Step::Behaviour => "Behaviour",
            Step::PerUser => "Per user",
            Step::Configuration => "Configuration",
            Step::Documentation => "Documentation",
            Step::Build => "Build & Test",
            Step::Publish => "Publish",
        }
    }

    /// Whether a diagnostic location belongs to this step.
    pub fn owns(self, location: &str) -> bool {
        let head = location.split(['.', '[']).next().unwrap_or_default();
        match self {
            Step::General => matches!(head, "app" | "deployment" | "portal" | "template"),
            Step::Source => head == "source",
            Step::Actions => matches!(head, "install" | "uninstall" | "repair"),
            Step::Detection => head == "detection",
            Step::Upgrade => head == "upgrade",
            Step::Behaviour => head == "behaviour",
            Step::PerUser => head == "per_user",
            Step::Configuration => head == "config",
            Step::Documentation | Step::Build | Step::Publish => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Modal {
    None,
    /// The installer that was dropped or picked, and a vendor to start from.
    NewPackage {
        installer: Option<String>,
        vendor: Option<String>,
    },
    NewVersion {
        project_dir: String,
        from: String,
    },
    Company(Option<String>),
    Doc(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Save {
    Saved,
    Pending,
    Failed(String),
}

#[derive(Clone, Copy)]
pub struct Ctx {
    pub info: RwSignal<Option<AppInfo>>,
    pub error: RwSignal<Option<String>>,
    pub view: RwSignal<View>,
    pub index: RwSignal<Option<IndexView>>,
    pub index_loading: RwSignal<bool>,
    pub selected: RwSignal<Option<(String, String, String)>>,
    pub open: RwSignal<Option<OpenView>>,
    pub project: RwSignal<Option<Project>>,
    pub preview: RwSignal<Option<Preview>>,
    /// The file the preview pane shows, by role (`files::SCRIPT`, ...). Read it through
    /// [`Ctx::shown`]: a file the preview no longer has falls back to the script.
    pub shown_file: RwSignal<String>,
    pub step: RwSignal<Step>,
    pub span: RwSignal<Option<String>>,
    pub save: RwSignal<Save>,
    pub modal: RwSignal<Modal>,
    pub toast: RwSignal<Option<String>>,
    pub catalog: RwSignal<Option<Arc<Catalog>>>,
    pub build_log: RwSignal<Vec<String>>,
    pub building: RwSignal<bool>,
    pub build_result: RwSignal<Option<Result<BuildReport, String>>>,
    pub build_note: RwSignal<String>,
    pub test_log: RwSignal<Vec<String>>,
    /// Test runs and the sandbox session outlive the Build & Test view: a run that ends
    /// after you left the step still lands here, and the buttons stay off until it does.
    pub test_running: RwSignal<bool>,
    pub test_info: RwSignal<Option<TestInfo>>,
    pub session: RwSignal<Option<SessionInfo>>,
    pub session_busy: RwSignal<bool>,
    pub publishing: RwSignal<bool>,
    pub publish_log: RwSignal<Vec<String>>,
    /// "saved", "saving…" or "not saved" for NOTES.md.
    pub notes_state: RwSignal<&'static str>,
    pub menu: RwSignal<Option<crate::menu::Menu>>,
    /// The mark for the last refresh; read it when `flash_tick` changes.
    pub flash: StoredValue<Flash>,
    /// Bumped when `flash` is set or cleared, so the script pane applies it.
    pub flash_tick: RwSignal<u64>,
    /// The fields edited since the last save, gathered over the debounce window.
    pending_keys: StoredValue<Vec<String>>,
    /// An edit without a key came in the same window (adding, removing or moving a row):
    /// the keys no longer say everything, or still name the rows by their old index.
    pending_unkeyed: StoredValue<bool>,
    generation: StoredValue<u64>,
    notes_gen: StoredValue<u64>,
    /// NOTES.md text waiting to be saved, with the package it belongs to.
    notes_pending: StoredValue<Option<(String, String)>>,
    toast_gen: StoredValue<u64>,
}

pub fn ctx() -> Ctx {
    expect_context::<Ctx>()
}

impl Ctx {
    pub fn new() -> Self {
        Self {
            info: RwSignal::new(None),
            error: RwSignal::new(None),
            view: RwSignal::new(View::Start),
            index: RwSignal::new(None),
            index_loading: RwSignal::new(false),
            selected: RwSignal::new(None),
            open: RwSignal::new(None),
            project: RwSignal::new(None),
            preview: RwSignal::new(None),
            shown_file: RwSignal::new(files::SCRIPT.to_string()),
            step: RwSignal::new(Step::General),
            span: RwSignal::new(None),
            save: RwSignal::new(Save::Saved),
            modal: RwSignal::new(Modal::None),
            toast: RwSignal::new(None),
            catalog: RwSignal::new(None),
            build_log: RwSignal::new(Vec::new()),
            building: RwSignal::new(false),
            build_result: RwSignal::new(None),
            build_note: RwSignal::new(String::new()),
            test_log: RwSignal::new(Vec::new()),
            test_running: RwSignal::new(false),
            test_info: RwSignal::new(None),
            session: RwSignal::new(None),
            session_busy: RwSignal::new(false),
            publishing: RwSignal::new(false),
            publish_log: RwSignal::new(Vec::new()),
            notes_state: RwSignal::new("saved"),
            menu: RwSignal::new(None),
            flash: StoredValue::new(Flash::default()),
            flash_tick: RwSignal::new(0),
            pending_keys: StoredValue::new(Vec::new()),
            pending_unkeyed: StoredValue::new(false),
            generation: StoredValue::new(0),
            notes_gen: StoredValue::new(0),
            notes_pending: StoredValue::new(None),
            toast_gen: StoredValue::new(0),
        }
    }

    pub fn settings(&self) -> Option<Settings> {
        self.info.with(|i| i.as_ref().map(|i| i.settings.clone()))
    }

    pub fn features(&self) -> Features {
        self.info
            .with(|i| i.as_ref().map(|i| i.settings.features))
            .unwrap_or_default()
    }

    /// The role of the file the preview pane shows.
    pub fn shown(&self) -> String {
        let role = self.shown_file.get();
        let there = self
            .preview
            .with(|p| p.as_ref().is_some_and(|p| p.has(&role)));
        if there {
            role
        } else {
            files::SCRIPT.to_string()
        }
    }

    /// [`Ctx::shown`] without tracking.
    pub fn shown_untracked(&self) -> String {
        untrack(|| self.shown())
    }

    pub fn read_only(&self) -> bool {
        self.open.with(|o| o.as_ref().is_none_or(|o| o.read_only))
    }

    pub fn project_dir(&self) -> Option<String> {
        self.open
            .with_untracked(|o| o.as_ref().map(|o| o.project_dir.clone()))
    }

    pub fn say(&self, text: impl Into<String>) {
        let n = self.toast_gen.get_value() + 1;
        self.toast_gen.set_value(n);
        self.toast.set(Some(text.into()));
        let me = *self;
        set_timeout(
            move || {
                if me.toast_gen.get_value() == n {
                    me.toast.set(None);
                }
            },
            Duration::from_millis(3200),
        );
    }

    /// Changes the open project; saving and the preview follow shortly after.
    pub fn edit(&self, f: impl FnOnce(&mut Project)) {
        self.change(Vec::new(), f);
    }

    /// Like [`Ctx::edit`], for a field the preview can name: `key` as `validate.rs` names
    /// it (`deployment.deploy_mode`, `install[3].params.Path`).
    pub fn edit_at(&self, key: impl Into<String>, f: impl FnOnce(&mut Project)) {
        self.change(vec![key.into()], f);
    }

    /// Like [`Ctx::edit_at`], for an edit that changes several fields at once.
    pub fn edit_keys<S: Into<String>>(
        &self,
        keys: impl IntoIterator<Item = S>,
        f: impl FnOnce(&mut Project),
    ) {
        self.change(keys.into_iter().map(Into::into).collect(), f);
    }

    /// `keys` empty: the edit names no field, and the preview marks by diff alone.
    fn change(&self, keys: Vec<String>, f: impl FnOnce(&mut Project)) {
        if self.read_only() {
            self.say("The package is open read-only");
            return;
        }
        self.project.update(|p| {
            if let Some(p) = p {
                f(p);
            }
        });
        if keys.is_empty() {
            self.pending_unkeyed.set_value(true);
        } else {
            self.pending_keys.update_value(|pending| {
                for key in keys {
                    if !pending.contains(&key) {
                        pending.push(key);
                    }
                }
            });
        }
        self.save.set(Save::Pending);
        let n = self.generation.get_value() + 1;
        self.generation.set_value(n);
        let me = *self;
        set_timeout(
            move || {
                if me.generation.get_value() == n {
                    spawn_local(async move { me.save_now().await });
                }
            },
            Duration::from_millis(450),
        );
    }

    /// Saves what is still waiting: the project's last edits and NOTES.md. Everything that
    /// replaces the open package (close, open, company switch, reload, quit) awaits it.
    pub async fn flush(self) {
        if let Some((dir, text)) = self.take_notes() {
            self.save_notes(dir, text).await;
        }
        if self.save.get_untracked() == Save::Pending {
            // The debounce timer finds a newer generation and does nothing.
            self.generation.update_value(|n| *n += 1);
            self.save_now().await;
        }
    }

    /// NOTES.md changed; it is saved shortly after, for the package open now.
    pub fn edit_notes(&self, text: String) {
        let Some(dir) = self.project_dir() else {
            return;
        };
        self.notes_pending.set_value(Some((dir, text)));
        self.notes_state.set("saving…");
        let n = self.notes_gen.get_value() + 1;
        self.notes_gen.set_value(n);
        let me = *self;
        set_timeout(
            move || {
                if me.notes_gen.get_value() == n
                    && let Some((dir, text)) = me.take_notes()
                {
                    spawn_local(async move { me.save_notes(dir, text).await });
                }
            },
            Duration::from_millis(600),
        );
    }

    /// NOTES.md as last typed: the text still waiting to be saved, or the saved one.
    pub fn notes(&self) -> String {
        let dir = self.project_dir();
        self.notes_pending
            .with_value(|p| {
                p.as_ref()
                    .filter(|(d, _)| Some(d) == dir.as_ref())
                    .map(|(_, t)| t.clone())
            })
            .or_else(|| {
                self.open
                    .with_untracked(|o| o.as_ref().map(|o| o.notes.clone()))
            })
            .unwrap_or_default()
    }

    fn take_notes(&self) -> Option<(String, String)> {
        self.notes_gen.update_value(|n| *n += 1);
        let mut pending = None;
        self.notes_pending.update_value(|p| pending = p.take());
        pending
    }

    async fn save_notes(self, dir: String, text: String) {
        match api::run(
            "notes_save",
            json!({ "project_dir": dir, "text": text.clone() }),
        )
        .await
        {
            Ok(()) => {
                self.notes_state.set("saved");
                self.open.update(|o| {
                    if let Some(o) = o
                        && o.project_dir == dir
                    {
                        o.notes = text
                    }
                });
            }
            Err(e) => {
                self.notes_state.set("not saved");
                self.say(e);
            }
        }
    }

    /// Saves the project (when editable) and refreshes the preview, marking what the
    /// edits since the last save changed.
    pub async fn save_now(self) {
        let (Some(dir), Some(project)) = (self.project_dir(), self.project.get_untracked()) else {
            return;
        };
        let mut keys = Vec::new();
        self.pending_keys.update_value(|k| keys = std::mem::take(k));
        let unkeyed = self.pending_unkeyed.get_value();
        self.pending_unkeyed.set_value(false);
        if unkeyed {
            // Mark by diff alone.
            keys.clear();
        }
        if !self.read_only() {
            match api::call::<Project>(
                "save_project",
                json!({ "project_dir": dir, "project": project }),
            )
            .await
            {
                Ok(_) => self.save.set(Save::Saved),
                Err(e) => self.save.set(Save::Failed(e)),
            }
        }
        self.refresh_preview(Refresh::Edit(keys)).await;
    }

    /// Renders the preview again. For an edit or an outside change, the lines that differ
    /// from the preview on screen when the answer arrives are marked.
    pub async fn refresh_preview(self, why: Refresh) {
        let (Some(dir), Some(project)) = (self.project_dir(), self.project.get_untracked()) else {
            return;
        };
        match api::call::<Preview>(
            "preview",
            json!({ "project_dir": dir.clone(), "project": project }),
        )
        .await
        {
            // An answer for a package that is no longer open is dropped.
            Ok(_) if self.project_dir().as_deref() != Some(dir.as_str()) => {}
            Ok(p) => {
                let Some(shown) = self.shown_file.try_get_untracked() else {
                    return;
                };
                let (flash, show) = self
                    .preview
                    .try_with_untracked(|old| flash_for(&why, old.as_ref(), &p, &shown))
                    .unwrap_or_default();
                self.show_flash(flash);
                self.preview.try_set(Some(p));
                if let Some(role) = show {
                    self.shown_file.try_set(role.to_string());
                }
            }
            Err(e) => self.say(e),
        }
    }

    /// Stores the mark for the next render and clears it after [`FLASH_MS`]. An empty
    /// one clears whatever is still shown.
    fn show_flash(self, mut flash: Flash) {
        let generation = self.flash.with_value(|f| f.generation) + 1;
        flash.generation = generation;
        let lasts = !flash.is_empty();
        self.flash.set_value(flash);
        self.flash_tick.try_update(|n| *n += 1);
        if lasts {
            set_timeout(
                move || {
                    if self.flash.try_with_value(|f| f.generation) == Some(generation) {
                        self.flash.set_value(Flash {
                            generation,
                            ..Flash::default()
                        });
                        self.flash_tick.try_update(|n| *n += 1);
                    }
                },
                Duration::from_millis(FLASH_MS),
            );
        }
    }

    pub fn load_info(self) {
        spawn_local(async move {
            match api::call::<AppInfo>("app_info", api::None {}).await {
                Ok(i) => {
                    apply_theme(&i.settings.appearance.theme);
                    let has_company = i.settings.active_company.is_some();
                    self.info.set(Some(i));
                    if has_company {
                        self.load_index(false);
                    }
                }
                Err(e) => self.error.set(Some(e)),
            }
            if let Ok(c) = api::call::<Catalog>("catalog", api::None {}).await {
                self.catalog.set(Some(Arc::new(c)));
            }
        });
    }

    pub fn set_settings(self, s: Settings) {
        apply_theme(&s.appearance.theme);
        self.info.update(|i| {
            if let Some(i) = i {
                i.settings = s;
            }
        });
    }

    /// Applies a settings patch, e.g. `json!({"features": {"intune": false}})`.
    pub fn patch_settings(self, patch: serde_json::Value) {
        spawn_local(async move {
            match api::call::<Settings>("settings_update", json!({ "patch": patch })).await {
                Ok(s) => self.set_settings(s),
                Err(e) => self.say(e),
            }
        });
    }

    /// Shows the index first, then checks it against the folders.
    pub fn load_index(self, rescan: bool) {
        self.index_loading.set(true);
        spawn_local(async move {
            match api::call::<IndexView>("index", json!({ "rescan": rescan })).await {
                Ok(i) => {
                    let cached = i.cached;
                    self.index.set(Some(i));
                    if cached
                        && let Ok(fresh) =
                            api::call::<IndexView>("index", json!({ "rescan": true })).await
                    {
                        self.index.set(Some(fresh));
                    }
                }
                Err(e) => {
                    self.index.set(None);
                    self.say(e);
                }
            }
            self.index_loading.set(false);
        });
    }

    pub fn open_package(self, project_dir: String, mode: &'static str) {
        self.open_package_then(project_dir, mode, |_| {});
    }

    /// Opens a package, then does `then` with it open (build it, go to a step).
    pub fn open_package_then(
        self,
        project_dir: String,
        mode: &'static str,
        then: impl FnOnce(Ctx) + 'static,
    ) {
        spawn_local(async move {
            self.flush().await;
            match api::call::<OpenView>(
                "open_project",
                json!({ "project_dir": project_dir, "mode": mode }),
            )
            .await
            {
                Ok(o) => {
                    if let Some(h) = &o.held_by
                        && mode == "normal"
                    {
                        self.say(format!(
                            "Opened read-only: {} has it open on {}",
                            h.user, h.machine
                        ));
                    }
                    self.project.set(Some(o.project.clone()));
                    crate::editor::set_files(&o.files);
                    self.open.set(Some(o));
                    self.preview.set(None);
                    self.shown_file.set(files::SCRIPT.to_string());
                    self.save.set(Save::Saved);
                    self.notes_state.set("saved");
                    self.test_info.set(None);
                    self.build_log.set(Vec::new());
                    self.build_result.set(None);
                    self.span.set(None);
                    self.step.set(Step::General);
                    self.view.set(View::Editor);
                    self.refresh_preview(Refresh::Open).await;
                    then(self);
                }
                Err(e) => self.say(e),
            }
        });
    }

    /// Saves, then says how many errors and warnings the package has.
    pub fn validate(self) {
        self.view.set(View::Editor);
        spawn_local(async move {
            self.save_now().await;
            let (e, w) = self.counts();
            self.say(format!("{e} error(s), {w} warning(s)"));
        });
    }

    /// Re-reads the open package from disk, after an operation rewrote its project file.
    pub fn reload(self) {
        if let Some(dir) = self.project_dir() {
            let step = self.step.get_untracked();
            spawn_local(async move {
                self.flush().await;
                if let Ok(o) = api::call::<OpenView>(
                    "open_project",
                    json!({ "project_dir": dir, "mode": "normal" }),
                )
                .await
                {
                    self.project.set(Some(o.project.clone()));
                    crate::editor::set_files(&o.files);
                    self.open.set(Some(o));
                    self.step.set(step);
                    self.refresh_preview(Refresh::External).await;
                }
            });
        }
    }

    /// Someone took over the package this window has open, or its lock was removed: the
    /// window turns read-only and shows the package as it is on disk now. What was not
    /// saved yet is not written.
    pub fn lock_lost(self, project_dir: String, held_by: Option<LockInfo>) {
        let ours = self.open.with_untracked(|o| {
            o.as_ref()
                .is_some_and(|o| o.project_dir == project_dir && !o.read_only)
        });
        if !ours {
            return;
        }
        self.open.update(|o| {
            if let Some(o) = o {
                o.read_only = true;
                o.held_by = held_by.clone();
            }
        });
        self.say(match &held_by {
            Some(h) => format!(
                "{} took the package over on {}; it is read-only here now",
                h.user, h.machine
            ),
            None => "The lock on this package was removed; it is read-only here now".into(),
        });
        let step = self.step.get_untracked();
        spawn_local(async move {
            if let Ok(o) = api::call::<OpenView>(
                "open_project",
                json!({ "project_dir": project_dir, "mode": "readonly" }),
            )
            .await
                && self.project_dir().as_deref() == Some(o.project_dir.as_str())
            {
                self.project.set(Some(o.project.clone()));
                crate::editor::set_files(&o.files);
                self.open.set(Some(o));
                self.step.set(step);
                self.save.set(Save::Saved);
                self.refresh_preview(Refresh::External).await;
            }
        });
    }

    /// Saves what is pending, then closes the package and releases its lock.
    pub async fn close_package(self) {
        self.flush().await;
        let _ = api::run("close_project", api::None {}).await;
        self.open.set(None);
        self.project.set(None);
        self.preview.set(None);
    }

    /// Re-reads the test runs of the open package and the sandbox session.
    pub fn load_tests(self) {
        let Some(dir) = self.project_dir() else {
            return;
        };
        spawn_local(async move {
            if let Ok(i) = api::call::<TestInfo>("test_info", json!({ "project_dir": dir })).await
                && self.project_dir().as_deref() == Some(dir.as_str())
            {
                self.test_info.set(Some(i));
            }
            if let Ok(s) = api::call::<Option<SessionInfo>>("session_status", json!({})).await {
                self.session.set(s);
            }
        });
    }

    /// Saves what is pending, then closes the window.
    pub fn quit(self) {
        spawn_local(async move {
            self.flush().await;
            let _ = api::run("quit", api::None {}).await;
        });
    }

    pub fn build(self) {
        let Some(dir) = self.project_dir() else {
            return;
        };
        if self.read_only() {
            self.say("The package is open read-only");
            return;
        }
        self.step.set(Step::Build);
        self.building.set(true);
        self.build_log.set(Vec::new());
        self.build_result.set(None);
        spawn_local(async move {
            // Whatever is still waiting to be saved goes first.
            self.save_now().await;
            let note = self.build_note.get_untracked();
            let r = api::call::<BuildReport>("build", json!({ "project_dir": dir, "note": note }))
                .await;
            match &r {
                Ok(b) => self.say(format!("Built {}", b.package_name)),
                Err(_) => self.say("The build failed"),
            }
            let built = r.is_ok();
            self.build_result.set(Some(r));
            self.building.set(false);
            self.load_index(true);
            if built {
                // The build wrote new documents; list them.
                self.reload();
            }
        });
    }

    pub fn counts(&self) -> (usize, usize) {
        self.preview.with(|p| {
            p.as_ref().map_or((0, 0), |p| {
                let e = p
                    .diagnostics
                    .iter()
                    .filter(|d| d.severity == Severity::Error)
                    .count();
                (e, p.diagnostics.len() - e)
            })
        })
    }
}

/// What to mark when `new` replaces the preview `old` on screen, where the pane shows the
/// file `shown`; and the file to show instead, when the change is in another one.
fn flash_for(
    why: &Refresh,
    old: Option<&Preview>,
    new: &Preview,
    shown: &str,
) -> (Flash, Option<&'static str>) {
    let keys: &[String] = match why {
        Refresh::Open => return Default::default(),
        Refresh::Edit(keys) => keys,
        Refresh::External => &[],
    };
    let Some(old) = old else {
        return Default::default();
    };
    let shown = if old.has(shown) { shown } else { files::SCRIPT };
    let script = |p: &Preview| p.script.as_ref().map(|s| s.text.clone());
    if old.template != new.template
        || (keys.iter().any(|k| k == "template") && script(old) != script(new))
    {
        return (
            Flash {
                template_changed: true,
                ..Flash::default()
            },
            None,
        );
    }
    // Each file against its own old text, with its own spans: line numbers never cross
    // from one file to another. A file that just appeared has nothing to compare with.
    let mut marked = Vec::new();
    for role in files::ORDER {
        if let (Some((before, _)), Some((after, spans))) = (old.file(role), new.file(role)) {
            let hunks = marks(keys, before, after, spans);
            if !hunks.is_empty() {
                marked.push((role.to_string(), hunks));
            }
        }
    }
    let hit: Vec<&str> = marked.iter().map(|(r, _)| r.as_str()).collect();
    let show = files::choose(shown, keys, &hit);
    (
        Flash {
            files: marked,
            ..Flash::default()
        },
        show,
    )
}

/// The lines to mark in one file after an edit of `keys` (none: an outside change).
fn marks(keys: &[String], before: &str, after: &str, spans: &[FieldSpan]) -> Vec<Hunk> {
    // A span of an edited field wins over the diff; see `linediff::by_field`.
    let diff = linediff::diff(before, after);
    let spans: Vec<(&str, usize, usize)> = spans
        .iter()
        .map(|f| (f.key.as_str(), f.start, f.end))
        .collect();
    let Some(hunks) = linediff::by_field(keys, &spans, diff.as_deref()).or(diff) else {
        return Vec::new();
    };
    let changed: usize = hunks.iter().map(Hunk::new_lines).sum();
    let total = after.lines().count();
    if changed > FLASH_MAX_LINES || changed * 2 > total {
        return Vec::new();
    }
    hunks
}

pub fn apply_theme(theme: &str) {
    if let Some(el) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
    {
        match theme {
            "light" | "dark" => {
                let _ = el.set_attribute("data-theme", theme);
            }
            _ => {
                let _ = el.remove_attribute("data-theme");
            }
        }
    }
}

/// Today minus `days`, as `yyyy-MM-dd`.
pub fn days_ago(days: u32) -> String {
    let d = js_sys::Date::new_0();
    d.set_time(d.get_time() - f64::from(days) * 86_400_000.0);
    format!(
        "{:04}-{:02}-{:02}",
        d.get_full_year(),
        d.get_month() + 1,
        d.get_date()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(key: &str, start: usize, end: usize) -> FieldSpan {
        FieldSpan {
            key: key.into(),
            start,
            end,
        }
    }

    fn file(role: &str, text: &str, fields: Vec<FieldSpan>) -> PreviewFile {
        PreviewFile {
            role: role.into(),
            name: format!("{role}.ps1"),
            text: text.into(),
            fields,
        }
    }

    /// A script of 20 lines with the vendor on line 3, and a detection script of 12 with
    /// rule 0's key on line 9.
    fn preview(vendor: &str, key: &str) -> Preview {
        let mut script: Vec<String> = (1..=20).map(|n| format!("script {n}")).collect();
        script[2] = format!("$vendor = '{vendor}'");
        let mut detect: Vec<String> = (1..=12).map(|n| format!("detect {n}")).collect();
        detect[0] = format!("# Detection for {vendor}");
        detect[8] = format!("$path = '{key}'");
        Preview {
            script: Some(Script {
                text: script.join("\n"),
                spans: Vec::new(),
                fields: vec![span("app.vendor", 3, 3)],
            }),
            note: None,
            diagnostics: Vec::new(),
            psadt_version: "4.1.8".into(),
            template: "builtin".into(),
            files: vec![
                file(
                    files::DETECT,
                    &detect.join("\n"),
                    vec![
                        span("app.vendor", 1, 1),
                        span("detection[0]", 7, 11),
                        span("detection[0].key", 9, 9),
                    ],
                ),
                file(files::README, "a\nb\nc\nd\ne", Vec::new()),
            ],
        }
    }

    fn edit(keys: &[&str]) -> Refresh {
        Refresh::Edit(keys.iter().map(|k| k.to_string()).collect())
    }

    fn changed(start: usize, end: usize) -> Hunk {
        Hunk {
            new_start: start,
            new_end: end,
            deleted_only: false,
        }
    }

    #[test]
    fn each_file_is_marked_on_its_own_lines() {
        let old = preview("Pavlov", "SOFTWARE");
        // A rule: the detection script, on its own line 9, and the pane goes there.
        let new = preview("Pavlov", "SOFTWARE/7-Zip");
        let (flash, show) = flash_for(
            &edit(&["detection[0].key"]),
            Some(&old),
            &new,
            files::SCRIPT,
        );
        assert_eq!(flash.hunks(files::DETECT), [changed(9, 9)]);
        assert!(flash.hunks(files::SCRIPT).is_empty());
        assert_eq!(show, Some(files::DETECT));

        // The vendor: line 3 of the script, line 1 of the detection script. The pane
        // stays on the file it shows, as both are marked.
        let new = preview("Igor Pavlov", "SOFTWARE");
        let why = edit(&["app.vendor"]);
        let (flash, show) = flash_for(&why, Some(&old), &new, files::DETECT);
        assert_eq!(flash.hunks(files::SCRIPT), [changed(3, 3)]);
        assert_eq!(flash.hunks(files::DETECT), [changed(1, 1)]);
        assert_eq!(show, None);
        // From the document, which it does not reach, to the script.
        let (_, show) = flash_for(&why, Some(&old), &new, files::README);
        assert_eq!(show, Some(files::SCRIPT));
        // A file the preview no longer has is the script.
        let (_, show) = flash_for(&why, Some(&old), &new, files::DETECT_WS1);
        assert_eq!(show, None);

        // An outside change is found by diffing every file.
        let mut new = preview("Pavlov", "SOFTWARE");
        new.files[1].text = "a\nb\nC\nd\ne".into();
        let (flash, show) = flash_for(&Refresh::External, Some(&old), &new, files::SCRIPT);
        assert_eq!(
            flash.files,
            [(files::README.to_string(), vec![changed(3, 3)])]
        );
        assert_eq!(show, Some(files::README));

        // Opening marks nothing and moves nothing.
        let (flash, show) = flash_for(&Refresh::Open, Some(&old), &new, files::DETECT);
        assert!(flash.is_empty() && show.is_none());
    }
}
