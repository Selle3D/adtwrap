//! The window's state and the actions that change it.

use std::sync::Arc;
use std::time::Duration;

use adtwrap_types::{Catalog, Project, Severity};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use crate::api;
use crate::dto::*;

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
    Configuration,
    Documentation,
    Build,
    Publish,
}

impl Step {
    pub const ALL: [Step; 10] = [
        Step::General,
        Step::Source,
        Step::Actions,
        Step::Detection,
        Step::Upgrade,
        Step::Behaviour,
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
        if self.read_only() {
            self.say("The package is open read-only");
            return;
        }
        self.project.update(|p| {
            if let Some(p) = p {
                f(p);
            }
        });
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

    /// Saves the project (when editable) and refreshes the preview.
    pub async fn save_now(self) {
        let (Some(dir), Some(project)) = (self.project_dir(), self.project.get_untracked()) else {
            return;
        };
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
        self.refresh_preview().await;
    }

    pub async fn refresh_preview(self) {
        let (Some(dir), Some(project)) = (self.project_dir(), self.project.get_untracked()) else {
            return;
        };
        match api::call::<Preview>("preview", json!({ "project_dir": dir, "project": project }))
            .await
        {
            Ok(p) => self.preview.set(Some(p)),
            Err(e) => self.say(e),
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
                    self.save.set(Save::Saved);
                    self.notes_state.set("saved");
                    self.test_info.set(None);
                    self.build_log.set(Vec::new());
                    self.build_result.set(None);
                    self.span.set(None);
                    self.step.set(Step::General);
                    self.view.set(View::Editor);
                    self.refresh_preview().await;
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
                    self.refresh_preview().await;
                }
            });
        }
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
