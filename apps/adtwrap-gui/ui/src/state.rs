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

/// Changes kept for undo, per package.
const HISTORY: usize = 100;
/// Edits of the same fields closer together than this are one change for undo: typing a
/// word is undone as a whole.
const TYPING_MS: f64 = 1500.0;

/// The window reads again what colleagues may have changed at most this often when it gets
/// the focus back (ms).
const REFRESH_MS: f64 = 30_000.0;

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
    Build,
    Test,
    Documentation,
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
        Step::Build,
        Step::Test,
        Step::Documentation,
        Step::Publish,
    ];

    /// The rail's groups, in the order of [`Step::ALL`].
    pub const GROUPS: [(&'static str, &'static [Step]); 4] = [
        ("Package", &[Step::General, Step::Source]),
        ("Logic", &[Step::Actions, Step::Detection, Step::Upgrade]),
        ("Users", &[Step::Behaviour, Step::PerUser]),
        (
            "Ship",
            &[Step::Build, Step::Test, Step::Documentation, Step::Publish],
        ),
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
            Step::Build => "Build",
            Step::Test => "Test",
            Step::Documentation => "Documentation",
            Step::Publish => "Publish",
        }
    }

    /// The name the step is remembered by in `recent.toml`.
    pub fn key(self) -> &'static str {
        match self {
            Step::General => "general",
            Step::Source => "source",
            Step::Actions => "actions",
            Step::Detection => "detection",
            Step::Upgrade => "upgrade",
            Step::Behaviour => "behaviour",
            Step::PerUser => "per-user",
            Step::Build => "build",
            Step::Test => "test",
            Step::Documentation => "documentation",
            Step::Publish => "publish",
        }
    }

    pub fn from_key(key: &str) -> Option<Step> {
        Step::ALL.into_iter().find(|s| s.key() == key)
    }

    /// The step's number on the rail, from 1.
    pub fn number(self) -> usize {
        Step::ALL
            .iter()
            .position(|s| *s == self)
            .unwrap_or_default()
            + 1
    }

    /// Whether a diagnostic location belongs to this step.
    pub fn owns(self, location: &str) -> bool {
        let head = location.split(['.', '[']).next().unwrap_or_default();
        match self {
            Step::General => matches!(
                head,
                "app" | "deployment" | "portal" | "template" | "config"
            ),
            // A variant is set up under Source; its own rules are edited under Detection.
            Step::Source => {
                head == "source" || (head == "variants" && !location.contains(".detection"))
            }
            Step::Actions => matches!(head, "install" | "uninstall" | "repair" | "prerequisites"),
            Step::Detection => {
                head == "detection" || (head == "variants" && location.contains(".detection"))
            }
            Step::Upgrade => head == "upgrade",
            Step::Behaviour => head == "behaviour",
            Step::PerUser => head == "per_user",
            Step::Publish => matches!(
                head,
                "intune" | "configmgr" | "requirements" | "dependencies"
            ),
            Step::Build | Step::Test | Step::Documentation => false,
        }
    }

    /// The step a diagnostic location belongs to; what no form step owns is listed under
    /// Build.
    pub fn owning(location: &str) -> Step {
        Step::ALL
            .into_iter()
            .find(|s| s.owns(location))
            .unwrap_or(Step::Build)
    }
}

/// A SignServer sign-in typed for one build of one package. It is never logged.
#[derive(Clone)]
pub struct SignIn {
    pub project_dir: String,
    /// The address the dialog showed.
    pub url: String,
    pub user: String,
    pub password: String,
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
    /// Sets up a new company in a folder.
    CreateCompany,
    /// Finds the company folders in a shared folder, to add them; `folder` is looked in
    /// at once.
    FindCompanies {
        folder: Option<String>,
    },
    Doc(String),
    /// A question before a change of many things; the action waits in `Ctx::confirm_action`.
    /// `undoable`: Undo takes the change back, and the dialog says so. `danger`: it deletes
    /// or discards something, and the button that goes ahead is red.
    Confirm {
        title: String,
        text: String,
        ok: String,
        undoable: bool,
        danger: bool,
    },
    /// The SignServer user name and password, asked before a build; `test`: build and test.
    SignIn {
        project_dir: String,
        url: String,
        test: bool,
    },
}

/// What the last publish of the package open did, shown under the card it was started
/// from (`Ctx::publish_target`).
#[derive(Debug, Clone, PartialEq)]
pub struct Published {
    pub text: String,
    /// What went through, but not quite as asked (an icon Intune did not get).
    pub warnings: Vec<String>,
    /// The Intune app it became and its page in the admin center, for Open in Intune.
    pub intune_app: Option<(String, String)>,
}

/// A message at the bottom right; `undo` offers to take the last change back.
#[derive(Debug, Clone, PartialEq)]
pub struct Toast {
    pub text: String,
    pub undo: bool,
}

/// A message kept in the activity list for the session.
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    /// `HH:mm`
    pub time: String,
    pub text: String,
}

type Action = std::sync::Arc<dyn Fn() + Send + Sync>;

/// The project before each change (`undo`) and the ones undone (`redo`), for the package
/// open.
#[derive(Default)]
struct History {
    undo: Vec<Project>,
    redo: Vec<Project>,
    /// The fields of the last edit and when it was made, to join keystrokes.
    last: (Vec<String>, f64),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Save {
    Saved,
    Pending,
    Failed(String),
}

/// What the pane beside the Test step shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TestPane {
    /// The run picked in the Runs table: its logs, screenshot and footprint.
    Details,
    /// The run going on now (or the last one of this window): its steps and the log.
    Log,
    /// The live preview of the files, as on the other steps.
    Script,
}

/// What the pane beside the Publish step shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PublishPane {
    /// The app as the chosen tool gets it, page by page.
    Preview,
    /// The publish going on, or the last one: its progress, log and result.
    Log,
    Script,
}

/// The files (role and name) asked of the release, and what it answered.
pub type BuiltRead = (Vec<(String, String)>, Result<BuiltFiles, String>);

/// What the pane beside the Build step shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BuildPane {
    /// The build going on, or the last one: its log and how it ended.
    Log,
    /// What the next build changes in the release, file by file.
    Changes,
    Script,
}

/// The choices of the Test step. They live in Ctx, so leaving the step does not reset them,
/// and the title bar's Build and test runs with them.
#[derive(Clone, Copy)]
pub struct TestChoices {
    pub place: RwSignal<String>,
    pub sequence: RwSignal<String>,
    pub mode: RwSignal<String>,
    pub network: RwSignal<bool>,
    pub footprint: RwSignal<bool>,
    pub checks: RwSignal<Vec<String>>,
    pub keep_open: RwSignal<bool>,
    /// A built earlier version to install first; empty for none. It belongs to the package
    /// open, so opening another one clears it.
    pub previous: RwSignal<String>,
    /// Install the package's prerequisites before the first step, so an uninstall is judged
    /// without them; off, the run shows the package install them.
    pub prerequisites_first: RwSignal<bool>,
}

impl TestChoices {
    fn new(d: TestSettings) -> Self {
        Self {
            place: RwSignal::new(d.place),
            sequence: RwSignal::new(d.sequence),
            mode: RwSignal::new(d.mode),
            network: RwSignal::new(d.network),
            footprint: RwSignal::new(d.footprint),
            checks: RwSignal::new(d.checks),
            keep_open: RwSignal::new(d.keep_open),
            previous: RwSignal::new(String::new()),
            prerequisites_first: RwSignal::new(true),
        }
    }

    /// Back to the defaults from Settings (`[test]` in settings.toml).
    pub fn reset(&self, d: &TestSettings) {
        self.place.set(d.place.clone());
        self.sequence.set(d.sequence.clone());
        self.mode.set(d.mode.clone());
        self.network.set(d.network);
        self.prerequisites_first.set(true);
        self.footprint.set(d.footprint);
        self.checks.set(d.checks.clone());
        self.keep_open.set(d.keep_open);
    }
}

/// When a long operation started, for the running time next to its busy hint and the
/// time it took in the activity list.
#[derive(Clone, Copy)]
pub struct Timer(RwSignal<Option<f64>>);

impl Timer {
    fn new() -> Self {
        Self(RwSignal::new(None))
    }

    pub fn start(&self) {
        self.0.set(Some(js_sys::Date::now()));
    }

    /// Stops the timer; how long it ran, as [`elapsed`] writes it.
    pub fn stop(&self) -> String {
        let since = self.0.try_get_untracked().flatten();
        self.0.try_set(None);
        since
            .map(|t| elapsed(js_sys::Date::now() - t))
            .unwrap_or_default()
    }

    fn running(&self) -> bool {
        self.0.try_with_untracked(Option::is_some).unwrap_or(false)
    }
}

/// `0:42`, `12:05`: a duration in milliseconds, as minutes and seconds.
pub fn elapsed(ms: f64) -> String {
    let s = (ms.max(0.0) / 1000.0).floor() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

#[derive(Clone, Copy)]
pub struct Ctx {
    pub info: RwSignal<Option<AppInfo>>,
    pub error: RwSignal<Option<String>>,
    pub view: RwSignal<View>,
    pub index: RwSignal<Option<IndexView>>,
    pub index_loading: RwSignal<bool>,
    /// How the index on screen was read.
    pub index_read: RwSignal<IndexRead>,
    /// What reading is under way while `index_loading`.
    pub index_reading: RwSignal<IndexRead>,
    /// Bumped by each reading of the index; an answer to an older one is dropped.
    index_gen: StoredValue<u64>,
    /// Why the company's packages could not be read (its folder is not reachable).
    pub index_error: RwSignal<Option<String>>,
    /// The active company's settings and templates (`company_get`): what Settings shows,
    /// and what the company has decided for everyone ([`Ctx::features`]).
    pub company: RwSignal<Option<CompanyView>>,
    /// Why the active company could not be read.
    pub company_error: RwSignal<Option<String>>,
    /// Why a company field was not saved, by its path (`intune.tenant_id`); the field keeps
    /// what was typed, so a refresh leaves it alone.
    pub company_field_errors: RwSignal<Vec<(String, String)>>,
    /// A colleague changed a company field that is being edited here; the field kept what
    /// it shows, and Settings offers Reload.
    pub company_newer: RwSignal<bool>,
    /// Bumped by each reading or save of the company; an older answer is dropped.
    company_gen: StoredValue<u64>,
    /// Bumped when the window comes back and reads again what colleagues may have changed;
    /// the selected version's detail and the Settings lists follow it.
    pub refreshed: RwSignal<u64>,
    /// When the window last read again what colleagues may have changed (ms).
    last_refresh: StoredValue<f64>,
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
    /// The template open under Settings, and its saves (see `templates::Tp`).
    pub template_open: RwSignal<Option<crate::dto::TemplateView>>,
    pub template_conflict: RwSignal<bool>,
    pub template_queue: StoredValue<(u64, u64)>,
    pub modal: RwSignal<Modal>,
    pub toast: RwSignal<Option<Toast>>,
    /// An error that stays at the bottom right until it is closed; see [`Ctx::fail`].
    pub alert: RwSignal<Option<String>>,
    /// Important messages of this session, newest last; the bell in the status bar.
    pub activity: RwSignal<Vec<Activity>>,
    /// Messages added since the list was last looked at.
    pub activity_unread: RwSignal<usize>,
    pub activity_open: RwSignal<bool>,
    /// How many changes can be undone and redone, for the buttons.
    pub undo_depth: RwSignal<(usize, usize)>,
    history: StoredValue<History>,
    confirm_action: StoredValue<Option<Action>>,
    /// The SignServer sign-in for the next build only; taken when the build starts.
    pub sign_in: StoredValue<Option<SignIn>>,
    /// A file dropped on the step that takes it (a `.reg` on Actions or Per user).
    pub dropped: RwSignal<Option<String>>,
    /// Whether General shows its rarely changed fields; remembered in local storage.
    pub general_more: RwSignal<bool>,
    pub catalog: RwSignal<Option<Arc<Catalog>>>,
    pub build_log: RwSignal<Vec<String>>,
    pub building: RwSignal<bool>,
    /// Build and test is building, and the test follows unless it is cancelled meanwhile.
    pub test_after_build: RwSignal<bool>,
    pub build_result: RwSignal<Option<Result<BuildReport, String>>>,
    pub build_note: RwSignal<String>,
    pub test_log: RwSignal<Vec<String>>,
    /// Why the last test run or sandbox step failed, shown under the Run section until the
    /// next one starts.
    pub test_error: RwSignal<Option<String>>,
    /// Test runs and the sandbox session outlive the Test step: a run that ends
    /// after you left the step still lands here, and the buttons stay off until it does.
    pub test_running: RwSignal<bool>,
    pub test_info: RwSignal<Option<TestInfo>>,
    pub session: RwSignal<Option<SessionInfo>>,
    pub session_busy: RwSignal<bool>,
    /// The pane beside the Test step, and the run it shows (an index into the recorded
    /// runs; none is the newest).
    pub test_pane: RwSignal<TestPane>,
    pub test_pick: RwSignal<Option<usize>>,
    pub publish_pane: RwSignal<PublishPane>,
    pub build_pane: RwSignal<BuildPane>,
    /// The files of the release as the last build wrote them, with the files (role and
    /// name) they were asked for; `None` until the Changes tab needs them.
    pub built_files: RwSignal<Option<BuiltRead>>,
    pub test_choices: TestChoices,
    /// The project as it was built last in this session; the rail compares it with the
    /// project to say whether the build is up to date.
    pub built: RwSignal<Option<Project>>,
    /// A diagnostic location to show: set when a problem is clicked, so a step that
    /// selects what it edits (Actions) selects it; the field is then focused.
    pub target: RwSignal<Option<String>>,
    pub publishing: RwSignal<bool>,
    /// What the last build left in Release for the deployment tools; read for the open
    /// package by [`Ctx::load_release`].
    pub release: RwSignal<Option<PublishInfo>>,
    /// Now, while a timer runs; ticks once a second for the running times.
    pub now: RwSignal<f64>,
    pub build_timer: Timer,
    pub test_timer: Timer,
    /// The sandbox session's start and steps.
    pub session_timer: Timer,
    pub publish_timer: Timer,
    /// Published to Configuration Manager in this session.
    pub published: RwSignal<bool>,
    pub publish_log: RwSignal<Vec<String>>,
    /// How the last publish (or dry run) ended, for the card of `publish_target`.
    pub publish_result: RwSignal<Option<Result<Published, String>>>,
    /// Which tool the publish log is for: `sccm` or `intune`.
    pub publish_target: RwSignal<&'static str>,
    /// Bytes of the Intune upload sent so far, and in all.
    pub intune_upload: RwSignal<Option<(u64, u64)>>,
    /// "saved", "saving…" or "not saved" for NOTES.md.
    pub notes_state: RwSignal<&'static str>,
    pub menu: RwSignal<Option<crate::menu::Menu>>,
    /// How PowerShell Editor Services stands for the script editors: `idle` (no editor has
    /// started it yet), `starting`, `ready` or `unavailable`, and why when unavailable.
    pub lsp: RwSignal<(String, String)>,
    /// The Settings tab shown; it stays when the view is left.
    pub settings_tab: RwSignal<crate::settings::Tab>,
    /// The deployment tool whose tab the Publish step shows; it stays when the step is left.
    pub publish_tab: RwSignal<&'static str>,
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
    /// A save of the project is on its way to disk; the next one waits for it.
    saving: StoredValue<bool>,
    /// The project as the file held it when last read or written: what a save compares
    /// with, so a change made outside the window since is kept, not written over.
    disk: StoredValue<Option<Project>>,
    notes_gen: StoredValue<u64>,
    /// NOTES.md text waiting to be saved, with the package it belongs to.
    notes_pending: StoredValue<Option<(String, String)>>,
    /// The editors of the company's files on screen (a template script, an extension
    /// module); Ctrl+S and closing save what waits in each ([`crate::docfile`]).
    pub docs: StoredValue<Vec<crate::docfile::Doc>>,
    /// Bumped by each reading of the catalog; an older answer is dropped.
    catalog_gen: StoredValue<u64>,
    /// The package and template the catalog on screen was read for: the steps can use the
    /// functions of the extension module that package gets.
    catalog_for: StoredValue<(Option<String>, Option<String>)>,
    toast_gen: StoredValue<u64>,
    /// What the toast's Undo does when the change was not to the package (a company list,
    /// a template): None, it is the package's own Undo.
    toast_undo: StoredValue<Option<Action>>,
    /// The step each package was left on, by project folder (lower case), for this
    /// session.
    last_steps: StoredValue<Vec<(String, Step)>>,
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
            index_read: RwSignal::new(IndexRead::Index),
            index_reading: RwSignal::new(IndexRead::Index),
            index_gen: StoredValue::new(0),
            index_error: RwSignal::new(None),
            company: RwSignal::new(None),
            company_error: RwSignal::new(None),
            company_field_errors: RwSignal::new(Vec::new()),
            company_newer: RwSignal::new(false),
            company_gen: StoredValue::new(0),
            refreshed: RwSignal::new(0),
            // The window starts by reading everything; the first focus is not a return.
            last_refresh: StoredValue::new(js_sys::Date::now()),
            selected: RwSignal::new(None),
            open: RwSignal::new(None),
            project: RwSignal::new(None),
            preview: RwSignal::new(None),
            shown_file: RwSignal::new(files::SCRIPT.to_string()),
            step: RwSignal::new(Step::General),
            span: RwSignal::new(None),
            save: RwSignal::new(Save::Saved),
            template_open: RwSignal::new(None),
            template_conflict: RwSignal::new(false),
            template_queue: StoredValue::new((0, 0)),
            modal: RwSignal::new(Modal::None),
            toast: RwSignal::new(None),
            alert: RwSignal::new(None),
            activity: RwSignal::new(Vec::new()),
            activity_unread: RwSignal::new(0),
            activity_open: RwSignal::new(false),
            undo_depth: RwSignal::new((0, 0)),
            history: StoredValue::new(History::default()),
            confirm_action: StoredValue::new(None),
            sign_in: StoredValue::new(None),
            dropped: RwSignal::new(None),
            general_more: RwSignal::new(stored_flag(GENERAL_MORE)),
            catalog: RwSignal::new(None),
            build_log: RwSignal::new(Vec::new()),
            building: RwSignal::new(false),
            test_after_build: RwSignal::new(false),
            build_result: RwSignal::new(None),
            build_note: RwSignal::new(String::new()),
            test_log: RwSignal::new(Vec::new()),
            test_error: RwSignal::new(None),
            test_running: RwSignal::new(false),
            test_info: RwSignal::new(None),
            session: RwSignal::new(None),
            session_busy: RwSignal::new(false),
            test_pane: RwSignal::new(TestPane::Details),
            test_pick: RwSignal::new(None),
            publish_pane: RwSignal::new(PublishPane::Preview),
            build_pane: RwSignal::new(BuildPane::Changes),
            built_files: RwSignal::new(None),
            test_choices: TestChoices::new(TestSettings::default()),
            built: RwSignal::new(None),
            target: RwSignal::new(None),
            publishing: RwSignal::new(false),
            release: RwSignal::new(None),
            now: RwSignal::new(0.0),
            build_timer: Timer::new(),
            test_timer: Timer::new(),
            session_timer: Timer::new(),
            publish_timer: Timer::new(),
            published: RwSignal::new(false),
            publish_log: RwSignal::new(Vec::new()),
            publish_result: RwSignal::new(None),
            publish_target: RwSignal::new("sccm"),
            intune_upload: RwSignal::new(None),
            notes_state: RwSignal::new("saved"),
            menu: RwSignal::new(None),
            lsp: RwSignal::new(("idle".to_string(), String::new())),
            settings_tab: RwSignal::new(crate::settings::Tab::App),
            publish_tab: RwSignal::new("sccm"),
            flash: StoredValue::new(Flash::default()),
            flash_tick: RwSignal::new(0),
            pending_keys: StoredValue::new(Vec::new()),
            pending_unkeyed: StoredValue::new(false),
            generation: StoredValue::new(0),
            saving: StoredValue::new(false),
            disk: StoredValue::new(None),
            notes_gen: StoredValue::new(0),
            notes_pending: StoredValue::new(None),
            docs: StoredValue::new(Vec::new()),
            catalog_gen: StoredValue::new(0),
            catalog_for: StoredValue::new((None, None)),
            toast_gen: StoredValue::new(0),
            toast_undo: StoredValue::new(None),
            last_steps: StoredValue::new(Vec::new()),
        }
    }

    /// Ticks [`Ctx::now`] once a second while a timer runs.
    pub fn start_clock(self) {
        let _ = set_interval_with_handle(
            move || {
                let timers = [
                    self.build_timer,
                    self.test_timer,
                    self.session_timer,
                    self.publish_timer,
                ];
                if timers.iter().any(Timer::running) {
                    self.now.try_set(js_sys::Date::now());
                }
            },
            Duration::from_millis(1000),
        );
    }

    /// How long `timer` has run, while it runs: `0:42`.
    pub fn running_for(&self, timer: Timer) -> Option<String> {
        let since = timer.0.get()?;
        let now = self.now.get().max(since);
        Some(elapsed(now - since))
    }

    pub fn settings(&self) -> Option<Settings> {
        self.info.with(|i| i.as_ref().map(|i| i.settings.clone()))
    }

    /// The deployment tools in use: what the active company has decided for everyone,
    /// else the packager's own choice. Everything that shows or hides a tool reads this.
    pub fn features(&self) -> Features {
        let own = self
            .info
            .with(|i| i.as_ref().map(|i| i.settings.features))
            .unwrap_or_default();
        self.company_choices().features.over(own)
    }

    /// The deployment tools in use, in the order the Publish step shows them.
    pub fn tools(&self) -> Vec<&'static str> {
        let f = self.features();
        ["sccm", "intune", "workspaceone"]
            .into_iter()
            .filter(|t| f.get(t))
            .collect()
    }

    /// What the active company has decided for everyone, tracked.
    pub fn company_choices(&self) -> CompanyChoices {
        self.company
            .with(|v| v.as_ref().map(CompanyView::choices))
            .unwrap_or_default()
    }

    /// The toolkit version packages are built with: the company's, else the packager's.
    pub fn psadt_version(&self) -> String {
        self.company_choices()
            .psadt()
            .map(str::to_string)
            .or_else(|| {
                self.info
                    .with(|i| i.as_ref().map(|i| i.settings.psadt.default_version.clone()))
            })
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
        self.toast_for(text.into(), false, 3200);
    }

    /// Says what was removed, with Undo next to it for a while.
    pub fn say_undo(&self, text: impl Into<String>) {
        self.toast_for(text.into(), true, 6000);
    }

    /// Like [`Ctx::say_undo`] for a change outside the package, which the package's Undo
    /// does not hold: the toast's Undo runs `undo` instead.
    pub fn say_undo_with(&self, text: impl Into<String>, undo: impl Fn() + Send + Sync + 'static) {
        self.toast_for(text.into(), true, 8000);
        self.toast_undo.set_value(Some(std::sync::Arc::new(undo)));
    }

    /// The toast's Undo: its own action if it has one, else the package's Undo.
    pub fn toast_undone(&self) {
        self.toast.set(None);
        let mut own = None;
        self.toast_undo.update_value(|a| own = a.take());
        match own {
            Some(a) => a(),
            None => self.undo(),
        }
    }

    fn toast_for(&self, text: String, undo: bool, ms: u64) {
        let n = self.toast_gen.get_value() + 1;
        self.toast_gen.set_value(n);
        // A newer message replaces the toast, and its Undo with it.
        self.toast_undo.set_value(None);
        self.toast.try_set(Some(Toast { text, undo }));
        let me = *self;
        set_timeout(
            move || {
                if me.toast_gen.try_get_value() == Some(n) {
                    me.toast.try_set(None);
                }
            },
            Duration::from_millis(ms),
        );
    }

    /// Says `text` and keeps it in the activity list.
    pub fn note(&self, text: impl Into<String>) {
        let text = text.into();
        self.log(text.clone());
        self.say(text);
    }

    /// Keeps `text` in the activity list without a toast: for what the window already
    /// shows where it happened.
    pub fn log(&self, text: impl Into<String>) {
        let text = text.into();
        if text.trim().is_empty() {
            return;
        }
        let d = js_sys::Date::new_0();
        let time = format!("{:02}:{:02}", d.get_hours(), d.get_minutes());
        self.activity.try_update(|list| {
            list.push(Activity { time, text });
            // A session's worth; the oldest go first.
            if list.len() > 200 {
                list.remove(0);
            }
        });
        if self.activity_open.try_get_untracked() == Some(false) {
            self.activity_unread.try_update(|n| *n += 1);
        }
    }

    /// Says an error and keeps it on screen until it is closed; it goes into the activity
    /// list as well.
    pub fn fail(&self, text: impl Into<String>) {
        let text = text.into();
        if text.trim().is_empty() {
            return;
        }
        self.log(text.clone());
        self.alert.try_set(Some(text));
    }

    /// Asks before `action`: a change of many things at once, which Undo takes back.
    pub fn confirm(
        &self,
        title: impl Into<String>,
        text: impl Into<String>,
        ok: impl Into<String>,
        action: impl Fn() + Send + Sync + 'static,
    ) {
        self.ask(title.into(), text.into(), ok.into(), true, false, action);
    }

    /// Like [`Ctx::confirm`], for what Undo does not take back: a publish, a lock taken
    /// over, a file outside the project.
    pub fn confirm_final(
        &self,
        title: impl Into<String>,
        text: impl Into<String>,
        ok: impl Into<String>,
        action: impl Fn() + Send + Sync + 'static,
    ) {
        self.ask(title.into(), text.into(), ok.into(), false, false, action);
    }

    /// Like [`Ctx::confirm_final`], for a deletion or something lost: the button is red.
    pub fn confirm_danger(
        &self,
        title: impl Into<String>,
        text: impl Into<String>,
        ok: impl Into<String>,
        action: impl Fn() + Send + Sync + 'static,
    ) {
        self.ask(title.into(), text.into(), ok.into(), false, true, action);
    }

    fn ask(
        &self,
        title: String,
        text: String,
        ok: String,
        undoable: bool,
        danger: bool,
        action: impl Fn() + Send + Sync + 'static,
    ) {
        self.confirm_action
            .set_value(Some(std::sync::Arc::new(action)));
        self.modal.set(Modal::Confirm {
            title,
            text,
            ok,
            undoable,
            danger,
        });
    }

    /// What long operation is running, as the start of a sentence; None when none is.
    pub fn busy(&self) -> Option<&'static str> {
        let on = |s: RwSignal<bool>| s.try_get_untracked().unwrap_or(false);
        if on(self.building) {
            Some("A build")
        } else if on(self.test_running) {
            Some("A test run")
        } else if on(self.publishing) {
            Some("A publish")
        } else if on(self.session_busy) {
            Some("A step in the sandbox session")
        } else {
            None
        }
    }

    /// Does `action` now, or, while a long operation runs, after asking: `doing` says what
    /// the action is ("Opening another package") and `then` what becomes of the operation.
    fn when_idle(
        self,
        title: &str,
        doing: &str,
        then: &str,
        ok: &str,
        action: impl Fn() + Send + Sync + 'static,
    ) {
        match self.busy() {
            None => action(),
            Some(what) => self.confirm_final(
                title,
                format!("{what} is still running. {doing} now {then}"),
                ok,
                action,
            ),
        }
    }

    /// Runs the confirmed action, once; the dialog closes first.
    pub fn confirmed(&self) {
        let mut action = None;
        self.confirm_action.update_value(|a| action = a.take());
        self.modal.set(Modal::None);
        if let Some(a) = action {
            a();
        }
    }

    /// Like [`Ctx::edit`] for a removal: the toast says `what` and offers Undo.
    pub fn remove(&self, what: impl Into<String>, f: impl FnOnce(&mut Project)) {
        if self.read_only() {
            self.say("The package is open read-only");
            return;
        }
        self.edit(f);
        self.say_undo(what);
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
        let Some(before) = self.project.get_untracked() else {
            return;
        };
        let mut after = before.clone();
        f(&mut after);
        if after == before {
            return;
        }
        // Keystrokes in one field join the change before them.
        let now = js_sys::Date::now();
        self.history.update_value(|h| {
            let joins = !keys.is_empty() && h.last.0 == keys && now - h.last.1 < TYPING_MS;
            if !joins {
                push_bounded(&mut h.undo, before);
            }
            h.redo.clear();
            h.last = (keys.clone(), now);
        });
        self.show_depth();
        self.project.set(Some(after));
        self.changed(keys);
    }

    /// Saves and refreshes shortly after the project changed; `keys` as in
    /// [`Ctx::change`].
    fn changed(&self, keys: Vec<String>) {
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

    /// Takes the last change back; it is saved like any edit.
    pub fn undo(&self) {
        self.step_history(true);
    }

    /// Makes the last undone change again.
    pub fn redo(&self) {
        self.step_history(false);
    }

    fn step_history(&self, back: bool) {
        if self.project_dir().is_none() {
            return;
        }
        if self.read_only() {
            self.say("The package is open read-only");
            return;
        }
        let Some(now) = self.project.get_untracked() else {
            return;
        };
        let mut target = None;
        self.history.update_value(|h| {
            let (from, to) = if back {
                (&mut h.undo, &mut h.redo)
            } else {
                (&mut h.redo, &mut h.undo)
            };
            if let Some(p) = from.pop() {
                push_bounded(to, now);
                target = Some(p);
            }
            // The next keystroke starts a change of its own.
            h.last = (Vec::new(), 0.0);
        });
        match target {
            Some(p) => {
                self.show_depth();
                self.project.set(Some(p));
                self.changed(Vec::new());
                self.say(if back { "Undone" } else { "Redone" });
            }
            None => self.say(if back {
                "Nothing to undo"
            } else {
                "Nothing to redo"
            }),
        }
    }

    /// Notes a change made outside the form (an import, the test findings) so it can be
    /// undone: `before` is the project as it was.
    fn record(&self, before: Project) {
        self.history.update_value(|h| {
            push_bounded(&mut h.undo, before);
            h.redo.clear();
            h.last = (Vec::new(), 0.0);
        });
        self.show_depth();
    }

    /// Another package: nothing to undo.
    fn clear_history(&self) {
        self.history.set_value(History::default());
        self.show_depth();
    }

    fn show_depth(&self) {
        let depth = self.history.with_value(|h| (h.undo.len(), h.redo.len()));
        self.undo_depth.try_set(depth);
    }

    /// Shows or hides General's rarely changed fields, and remembers it.
    pub fn set_general_more(&self, open: bool) {
        if self.general_more.get_untracked() != open {
            self.general_more.set(open);
            store_flag(GENERAL_MORE, open);
        }
    }

    /// Saves what is still waiting: the project's last edits and NOTES.md. Everything that
    /// replaces the open package (close, open, company switch, quit) awaits it, through
    /// [`Ctx::may_leave`]. What was not saved, and why, is returned.
    async fn flush(self) -> Vec<(String, String)> {
        let mut unsaved = self.flush_quiet().await;
        if let Err(why) = self.flush_project().await {
            unsaved.insert(0, ("the package".to_string(), why));
        }
        unsaved
    }

    /// Saves what is waiting before something that drops it, trying a save that failed
    /// once more. When it still cannot be saved the packager is asked; `false`: stay, so
    /// nothing is lost. `ok` is the button that goes on without saving.
    async fn may_leave(self, ok: &str) -> bool {
        const TITLE: &str = "Changes not saved";
        let unsaved = self.flush().await;
        if unsaved.is_empty() {
            return true;
        }
        let what = unsaved
            .iter()
            .map(|(what, why)| format!("{} was not saved: {why}", crate::docfile::capital(what)))
            .collect::<Vec<_>>()
            .join("\n");
        self.log(what.clone());
        let yes = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let answer = yes.clone();
        self.confirm_danger(
            TITLE,
            format!("{what}\n\nGoing on loses these changes. Cancel keeps them here, to save again with Ctrl+S."),
            ok,
            move || answer.store(true, std::sync::atomic::Ordering::Relaxed),
        );
        // The dialog closes and its action runs in one go, so the answer is in once it is gone.
        while self
            .modal
            .with_untracked(|m| matches!(m, Modal::Confirm { title, .. } if title == TITLE))
        {
            pause(50).await;
        }
        yes.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Saves the project before the backend rewrites its file. `false`, and said, when it
    /// cannot be saved: the rewrite would start from an older project than the window
    /// shows, and the edits would be gone once it is read again.
    pub async fn saved(self) -> bool {
        self.save_now().await;
        if let Save::Failed(why) = self.save.get_untracked() {
            self.fail(format!(
                "Not done: the latest changes could not be saved ({why})"
            ));
            return false;
        }
        true
    }

    /// Saves NOTES.md and the company's files that are waiting; what was not saved, and
    /// why, is returned.
    async fn flush_quiet(self) -> Vec<(String, String)> {
        let mut unsaved = Vec::new();
        if let Some((dir, text)) = self.take_notes()
            && let Err(why) = self.save_notes(dir, text).await
        {
            unsaved.push(("NOTES.md".to_string(), why));
        }
        for doc in self.docs.get_value() {
            if let Some(text) = doc.take_pending()
                && let Err(why) = doc.write(text).await
            {
                unsaved.push((doc.what(), why));
            }
        }
        unsaved
    }

    /// Saves the project if an edit is waiting or its last save failed.
    async fn flush_project(self) -> Result<(), String> {
        loop {
            // Read-only, a package has nothing of its own to save.
            if self.project_dir().is_none()
                || self.read_only()
                || self.save.get_untracked() == Save::Saved
            {
                return Ok(());
            }
            // The debounce timer finds a newer generation and does nothing.
            self.generation.update_value(|n| *n += 1);
            self.save_now().await;
            // Still waiting: an edit came in during the save, which goes too.
            if let Save::Failed(why) = self.save.get_untracked() {
                return Err(why);
            }
        }
    }

    /// Saves now what is waiting (Ctrl+S): the project, NOTES.md and a template script;
    /// a field being typed in is left first, so Settings saves it too.
    pub fn save_all(self) {
        if let Some(el) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.active_element())
            .and_then(|e| wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlElement>(e).ok())
        {
            // A change event is fired when a field loses focus; focus comes back after.
            let _ = el.blur();
            let _ = el.focus();
        }
        spawn_local(async move {
            let package = self.project_dir().is_some() && !self.read_only();
            if package {
                // A save of an unchanged project still writes it: Ctrl+S always saves.
                self.generation.update_value(|n| *n += 1);
                self.save_now().await;
            }
            let mut files = self.flush_quiet().await;
            // A file whose save was refused before is not waiting any more, and is still
            // not saved: its editor keeps the text until Reload.
            for doc in self.docs.get_value() {
                let what = doc.what();
                if doc.conflict.try_get_untracked() == Some(true)
                    && !files.iter().any(|(w, _)| *w == what)
                {
                    files.push((what, crate::docfile::CHANGED_ELSEWHERE.to_string()));
                }
            }
            let files = files
                .into_iter()
                .map(|(what, why)| format!("{what} is not: {why}"))
                .collect::<Vec<_>>()
                .join("\n");
            match (self.save.get_untracked(), files.is_empty()) {
                (Save::Failed(e), true) => self.fail(format!("Not saved: {e}")),
                (Save::Failed(e), false) => self.fail(format!(
                    "Not saved: {e}\nNor saved: {}",
                    files.replace(" is not: ", ": ")
                )),
                (_, false) if package => self.fail(format!("The package is saved; {files}")),
                (_, false) => self.fail(format!("Not saved: {}", files.replace(" is not: ", ": "))),
                (_, true) => self.say("Saved"),
            }
        });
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
                    spawn_local(async move {
                        if let Err(why) = me.save_notes(dir, text).await {
                            me.say(why);
                        }
                    });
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

    async fn save_notes(self, dir: String, text: String) -> Result<(), String> {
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
                Ok(())
            }
            Err(e) => {
                self.notes_state.set("not saved");
                // Kept for the next save, unless something newer was typed.
                self.notes_pending.update_value(|p| {
                    p.get_or_insert((dir, text));
                });
                Err(e)
            }
        }
    }

    /// Saves the project (when editable) and refreshes the preview, marking what the
    /// edits since the last save changed.
    pub async fn save_now(self) {
        // One save at a time, so the file is written in the order of the edits: on a slow
        // share an earlier save that finished last would put older content back. The
        // project is read after the wait, so the save that waited writes the latest.
        while self.saving.get_value() {
            pause(25).await;
        }
        let (Some(dir), Some(project)) = (self.project_dir(), self.project.get_untracked()) else {
            return;
        };
        let generation = self.generation.get_value();
        let mut keys = Vec::new();
        self.pending_keys.update_value(|k| keys = std::mem::take(k));
        let unkeyed = self.pending_unkeyed.get_value();
        self.pending_unkeyed.set_value(false);
        if unkeyed {
            // Mark by diff alone.
            keys.clear();
        }
        if !self.read_only() {
            self.saving.set_value(true);
            let saved = api::call::<Project>(
                "save_project",
                json!({ "project_dir": dir, "project": project, "base": self.disk.get_value() }),
            )
            .await;
            self.saving.set_value(false);
            match saved {
                Ok(written) => {
                    let edited = self
                        .project
                        .with_untracked(|p| p.as_ref() != Some(&project));
                    // What the next save is compared with. After an edit meanwhile that is
                    // what the window sent: compared with the file, changes from outside
                    // that the window does not show would look taken back by the edit.
                    self.disk.set_value(Some(if edited {
                        project.clone()
                    } else {
                        written.clone()
                    }));
                    // The file had changes from outside the window: they were kept, and the
                    // window shows them now, unless an edit came in meanwhile.
                    if written != project && !edited {
                        self.project.set(Some(written));
                        self.note(
                            "adtwrap.toml was changed outside the window; those changes are kept",
                        );
                    }
                    // An edit that came in during the save waits for its own.
                    if self.generation.get_value() == generation {
                        self.save.set(Save::Saved);
                    }
                    // The admin center values on the Publish step are read from the file.
                    if self.step.get_untracked() == Step::Publish {
                        self.load_release(false);
                    }
                    // A template chosen: its functions are the steps' now.
                    self.catalog_follows();
                }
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

    /// Reads the commands the steps can use: the toolkit's and the functions of the
    /// extension module the package open gets (its template's, else the company's; with
    /// none open, the company's default template's). Read again when either may change.
    pub fn load_catalog(self) {
        let n = self.catalog_gen.get_value() + 1;
        self.catalog_gen.set_value(n);
        self.catalog_for.set_value(self.catalog_key());
        spawn_local(async move {
            if let Ok(cat) = api::call::<Catalog>("catalog", api::None {}).await
                && self.catalog_gen.try_get_value() == Some(n)
            {
                self.catalog.try_set(Some(Arc::new(cat)));
            }
        });
    }

    /// The package open and the template it names, which decide the catalog.
    fn catalog_key(self) -> (Option<String>, Option<String>) {
        let template = self
            .project
            .with_untracked(|p| p.as_ref().and_then(|p| p.template.clone()));
        (self.project_dir(), template)
    }

    /// The catalog again when the package open or its template changed since it was read.
    fn catalog_follows(self) {
        if self.catalog_for.get_value() != self.catalog_key() {
            self.load_catalog();
        }
    }

    pub fn load_info(self) {
        spawn_local(async move {
            match api::call::<AppInfo>("app_info", api::None {}).await {
                Ok(i) => {
                    apply_theme(&i.settings.appearance.theme);
                    let has_company = i.settings.active_company.is_some();
                    // At start only: later calls (after fetching the toolkit) leave the
                    // window as it is.
                    let starting = self.info.with_untracked(Option::is_none);
                    if starting {
                        self.test_choices.reset(&i.settings.test);
                    }
                    self.info.set(Some(i));
                    if has_company {
                        self.load_index(false);
                        if starting {
                            self.reopen_last();
                        }
                    }
                }
                Err(e) => self.error.set(Some(e)),
            }
            self.load_catalog();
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

    /// Companies were added (found in a folder, or created) and `s` is the settings with
    /// them: the window takes them over, and when no company was in use yet, the first of
    /// `names` is.
    pub fn companies_added(self, s: Settings, names: Vec<String>) {
        let before = self
            .info
            .with_untracked(|i| i.as_ref().and_then(|i| i.settings.active_company.clone()));
        let after = s.active_company.clone();
        self.set_settings(s);
        match (&after, names.first()) {
            (None, Some(first)) => self.use_company(first.clone(), true),
            // The first company added became the one in use: its packages are read.
            (Some(_), _) if after != before => {
                self.view.set(View::Start);
                self.selected.set(None);
                self.index.set(None);
                self.load_index(false);
            }
            _ => {}
        }
        if let [one] = names.as_slice() {
            self.note(format!("Added the company {one}"));
        } else if !names.is_empty() {
            self.note(format!("Added the companies {}", names.join(", ")));
        }
    }

    /// Makes `name` the active company: the open package is saved and closed first.
    /// `to_start`: the window goes to the company's packages as well.
    pub fn use_company(self, name: String, to_start: bool) {
        self.when_idle(
            "Switch company",
            "Switching company",
            "leaves it running, but its result is only noted under Activity.",
            "Switch anyway",
            move || {
                if to_start {
                    self.view.set(View::Start);
                }
                self.selected.set(None);
                self.use_company_now(name.clone());
            },
        );
    }

    fn use_company_now(self, name: String) {
        // A dialog left open was about the company being left (a new version of one of its
        // packages, say), with whatever it last answered still in it.
        self.modal.set(Modal::None);
        spawn_local(async move {
            if !self.close_package().await {
                return;
            }
            match api::call::<Settings>("company_use", json!({ "name": name })).await {
                Ok(s) => {
                    self.set_settings(s);
                    self.index.set(None);
                    self.load_index(false);
                }
                Err(e) => self.say(e),
            }
        });
    }

    /// A new reading of the index; what an older one answers after it is dropped.
    fn next_index_read(self, what: IndexRead) -> u64 {
        let n = self.index_gen.get_value() + 1;
        self.index_gen.set_value(n);
        self.index_loading.set(true);
        self.index_reading.set(what);
        n
    }

    fn index_current(self, n: u64) -> bool {
        self.index_gen.try_get_value() == Some(n)
    }

    /// `rescan`: every package is read again (Rescan), which is slow on a share with many
    /// packages. Without: the index is shown as it is, then checked against the folders by
    /// listing them, which finds packages added or removed outside adtwrap. Without an
    /// index the backend reads every package either way.
    pub fn load_index(self, rescan: bool) {
        let n = self.next_index_read(if rescan {
            IndexRead::Full
        } else {
            IndexRead::Index
        });
        self.index_error.set(None);
        spawn_local(async move {
            let r = api::call::<IndexView>("index", json!({ "rescan": rescan })).await;
            if !self.index_current(n) {
                return;
            }
            match r {
                Ok(i) => {
                    let cached = i.cached;
                    self.index_error.set(None);
                    self.show_index(
                        i,
                        if cached {
                            IndexRead::Index
                        } else {
                            IndexRead::Full
                        },
                    );
                    if cached {
                        self.index_reading.set(IndexRead::Check);
                        let fresh = api::call::<IndexView>(
                            "index",
                            json!({ "rescan": false, "check": true }),
                        )
                        .await;
                        if !self.index_current(n) {
                            return;
                        }
                        if let Ok(fresh) = fresh {
                            self.show_index(fresh, IndexRead::Check);
                        }
                    }
                }
                Err(e) => {
                    // Said in the package tree, with Try again: the folder may be on a
                    // share that is away for a moment.
                    self.index.set(None);
                    self.index_error.set(Some(e));
                }
            }
            self.index_loading.set(false);
        });
    }

    /// Brings the package tree in line with the index and the folders, without reading
    /// every package: after a build, test or publish (which update their own line) and when
    /// the window comes back. Selection and folds stay.
    pub fn check_index(self) {
        spawn_local(async move { self.check_index_now().await });
    }

    async fn check_index_now(self) {
        if self.no_company() {
            return;
        }
        let n = self.next_index_read(IndexRead::Check);
        let r = api::call::<IndexView>("index", json!({ "rescan": false, "check": true })).await;
        if !self.index_current(n) {
            return;
        }
        match r {
            Ok(i) => {
                self.index_error.set(None);
                self.show_index(i, IndexRead::Check);
            }
            // A tree on screen stays; without one, why is said with Try again.
            Err(e) => {
                if self.index.with_untracked(Option::is_none) {
                    self.index_error.set(Some(e));
                }
            }
        }
        self.index_loading.set(false);
    }

    fn show_index(self, i: IndexView, how: IndexRead) {
        // A version that is gone is no longer selected.
        let gone = self.selected.with_untracked(|s| {
            s.as_ref().is_some_and(|(vendor, app, version)| {
                !i.entries
                    .iter()
                    .any(|e| e.vendor == *vendor && e.app == *app && e.version == *version)
            })
        });
        if gone {
            self.selected.set(None);
        }
        self.index_read.set(how);
        self.index.set(Some(i));
    }

    fn no_company(self) -> bool {
        self.info.with_untracked(|i| {
            i.as_ref()
                .is_none_or(|i| i.settings.active_company.is_none())
        })
    }

    /// Reads the active company's settings and templates. `keep`: a field being edited
    /// (focused, or holding text that was not taken) keeps what it shows when a colleague
    /// changed it meanwhile, and Settings offers Reload ([`Ctx::company_newer`]).
    pub fn load_company(self, keep: bool) {
        let Some(name) = self
            .info
            .with_untracked(|i| i.as_ref().and_then(|i| i.settings.active_company.clone()))
        else {
            self.company.set(None);
            return;
        };
        let n = self.company_gen.get_value() + 1;
        self.company_gen.set_value(n);
        spawn_local(async move {
            let r = api::call::<CompanyView>("company_get", json!({ "name": name.clone() })).await;
            let still = self.company_gen.try_get_value() == Some(n)
                && self.info.with_untracked(|i| {
                    i.as_ref()
                        .is_some_and(|i| i.settings.active_company.as_deref() == Some(&name))
                });
            if !still {
                return;
            }
            match r {
                Ok(v) if keep => self.take_company(v),
                Ok(v) => {
                    self.company_newer.set(false);
                    self.company_error.set(None);
                    self.company.set(Some(v));
                }
                // A company on screen stays when its folder is away for a moment.
                Err(e) => {
                    if self.company.with_untracked(Option::is_none) {
                        self.company_error.set(Some(e));
                    }
                }
            }
        });
    }

    /// The company as a save gave it back: it is the newest there is.
    pub fn set_company(self, v: CompanyView) {
        self.company_gen.update_value(|n| *n += 1);
        self.company_newer.set(false);
        self.company.set(Some(v));
    }

    /// Takes `fresh` over, but a field being edited keeps the value it was read with.
    fn take_company(self, mut fresh: CompanyView) {
        self.company_error.set(None);
        let Some(old) = self
            .company
            .get_untracked()
            .filter(|old| old.name == fresh.name)
        else {
            self.company.set(Some(fresh));
            return;
        };
        let mut held: Vec<String> = self
            .company_field_errors
            .with_untracked(|e| e.iter().map(|(p, _)| p.clone()).collect());
        if let Some(p) = focused_company_field() {
            held.push(p);
        }
        let mut kept = false;
        for path in held {
            let was = value_at(&old.config, &path).cloned();
            if value_at(&fresh.config, &path) != was.as_ref() {
                set_value_at(&mut fresh.config, &path, was);
                kept = true;
            }
        }
        if kept {
            self.company_newer.set(true);
        }
        if old != fresh {
            self.company.set(Some(fresh));
        }
    }

    /// The window got the focus back: what colleagues may have changed is read again (the
    /// package tree, the selected version, the company's settings and the companies new in
    /// the shared folders). At most every [`REFRESH_MS`], and not while an operation runs
    /// or a dialog is open, as both show what they were started with.
    pub fn window_focused(self) {
        if self.busy().is_some() || self.modal.get_untracked() != Modal::None || self.no_company() {
            return;
        }
        // Files dropped into Files or SupportFiles meanwhile (a transform, a patch) are
        // offered at once, without waiting for the refresh below.
        if let Some(dir) = self.project_dir() {
            spawn_local(self.refresh_files(dir));
        }
        let now = js_sys::Date::now();
        if now - self.last_refresh.get_value() < REFRESH_MS {
            return;
        }
        self.last_refresh.set_value(now);
        self.load_company(true);
        // A colleague may have added a function to the company's extension module.
        self.load_catalog();
        spawn_local(async move {
            // A reading under way already answers for the folders.
            if !self.index_loading.get_untracked() {
                self.check_index_now().await;
            }
            // After the tree, so a version that is gone is no longer asked about.
            self.refreshed.update(|n| *n += 1);
        });
    }

    /// Reads the open package's Files and SupportFiles again, the list the steps offer.
    async fn refresh_files(self, dir: String) {
        let mut all = Vec::new();
        for folder in ["files", "support-files"] {
            match api::call::<Vec<String>>(
                "package_folder_files",
                json!({ "project_dir": dir.clone(), "folder": folder }),
            )
            .await
            {
                Ok(v) => all.extend(v),
                Err(_) => return,
            }
        }
        all.sort();
        if self.project_dir().as_deref() != Some(dir.as_str()) {
            return;
        }
        let changed = self
            .open
            .with_untracked(|o| o.as_ref().is_some_and(|o| o.files != all));
        if changed {
            crate::editor::set_files(&all);
            self.open.update(|o| {
                if let Some(o) = o {
                    o.files = all;
                }
            });
        }
    }

    pub fn open_package(self, project_dir: String, mode: &'static str) {
        self.open_package_then(project_dir, mode, None, |_| {});
    }

    /// Opens a package on `step`, or on the step it was left on, then does `then` with it
    /// open (build it, test it).
    pub fn open_package_then(
        self,
        project_dir: String,
        mode: &'static str,
        step: Option<Step>,
        then: impl FnOnce(Ctx) + Send + Sync + 'static,
    ) {
        // The same package again changes nothing a running operation reports to.
        let other = self
            .project_dir()
            .is_some_and(|d| !d.eq_ignore_ascii_case(&project_dir));
        if !other || self.busy().is_none() {
            self.open_package_now(project_dir, mode, step, then);
            return;
        }
        // The question may be answered more than once in theory; the open happens once.
        let then = std::sync::Mutex::new(Some(then));
        self.when_idle(
            "Open another package",
            "Opening another package",
            "leaves it running, but its result is only noted under Activity.",
            "Open anyway",
            move || {
                if let Some(t) = then.lock().ok().and_then(|mut t| t.take()) {
                    self.open_package_now(project_dir.clone(), mode, step, t);
                }
            },
        );
    }

    fn open_package_now(
        self,
        project_dir: String,
        mode: &'static str,
        step: Option<Step>,
        then: impl FnOnce(Ctx) + 'static,
    ) {
        spawn_local(async move {
            if !self.may_leave("Open without saving").await {
                return;
            }
            self.remember_step();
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
                    self.disk.set_value(Some(o.project.clone()));
                    self.clear_history();
                    crate::editor::set_files(&o.files);
                    let dir = o.project_dir.clone();
                    let last = o.last_step.clone();
                    self.open.set(Some(o));
                    self.preview.set(None);
                    self.shown_file.set(files::SCRIPT.to_string());
                    self.save.set(Save::Saved);
                    self.take_notes();
                    self.notes_state.set("saved");
                    self.test_info.set(None);
                    self.build_log.set(Vec::new());
                    self.build_result.set(None);
                    self.build_note.set(String::new());
                    self.test_error.set(None);
                    self.test_log.set(Vec::new());
                    self.test_pick.set(None);
                    self.test_pane.set(TestPane::Details);
                    self.publish_pane.set(PublishPane::Preview);
                    self.build_pane.set(BuildPane::Changes);
                    self.built_files.set(None);
                    self.publish_result.set(None);
                    self.publish_log.set(Vec::new());
                    self.built.set(None);
                    self.release.set(None);
                    self.published.set(false);
                    self.target.set(None);
                    self.test_choices.previous.set(String::new());
                    self.span.set(None);
                    let remembered = last.as_deref().and_then(Step::from_key);
                    self.step.set(
                        step.or_else(|| self.last_step(&dir))
                            .or(remembered)
                            .unwrap_or(Step::General),
                    );
                    self.view.set(View::Editor);
                    self.catalog_follows();
                    self.load_tests();
                    self.load_release(true);
                    self.refresh_preview(Refresh::Open).await;
                    then(self);
                }
                Err(e) => self.say(e),
            }
        });
    }

    /// Notes the step the open package is on, for when it is opened again.
    fn remember_step(self) {
        let Some(dir) = self.project_dir() else {
            return;
        };
        let dir = dir.to_lowercase();
        let step = self.step.get_untracked();
        self.last_steps.update_value(|list| {
            list.retain(|(d, _)| *d != dir);
            list.push((dir, step));
        });
    }

    /// The step the package in `dir` was left on in this session.
    fn last_step(self, dir: &str) -> Option<Step> {
        let dir = dir.to_lowercase();
        self.last_steps
            .with_value(|list| list.iter().find(|(d, _)| *d == dir).map(|(_, s)| *s))
    }

    /// Opens the package that was open when the window closed, on the step it was on,
    /// when Settings says so and it is still there.
    pub fn reopen_last(self) {
        let wanted = self
            .info
            .with_untracked(|i| i.as_ref().is_some_and(|i| i.settings.startup.reopen_last));
        if !wanted || self.open.with_untracked(Option::is_some) {
            return;
        }
        spawn_local(async move {
            if let Ok(Some(dir)) = api::call::<Option<String>>("recent_open", api::None {}).await
                && self.open.with_untracked(Option::is_none)
                && self.view.get_untracked() == View::Start
            {
                self.open_package(dir, "normal");
            }
        });
    }

    /// Shows where a diagnostic points: its step, and the field when the step has one for
    /// the location, focused and marked for a moment.
    pub fn jump(self, location: &str) {
        self.view.set(View::Editor);
        self.target.set(Some(location.to_string()));
        self.step.set(Step::owning(location));
        let location = location.to_string();
        // After the step's view is built and has selected what holds the field.
        set_timeout(
            move || {
                focus_field(&location);
                self.target.try_set(None);
            },
            Duration::from_millis(80),
        );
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
            // The step stays as it is: a reload never moves the window to another step.
            spawn_local(async move {
                // What cannot be saved stays in the window rather than being read over.
                let unsaved = self.flush().await;
                if !unsaved.is_empty() {
                    for (what, why) in unsaved {
                        self.fail(format!(
                            "{} was not saved: {why}",
                            crate::docfile::capital(&what)
                        ));
                    }
                    return;
                }
                if let Ok(o) = api::call::<OpenView>(
                    "open_project",
                    json!({ "project_dir": dir, "mode": "normal" }),
                )
                .await
                {
                    // What the operation changed can be undone like an edit.
                    if let Some(before) = self.project.get_untracked()
                        && before != o.project
                        && !o.read_only
                    {
                        self.record(before);
                    }
                    self.project.set(Some(o.project.clone()));
                    self.disk.set_value(Some(o.project.clone()));
                    crate::editor::set_files(&o.files);
                    self.open.set(Some(o));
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
        spawn_local(async move {
            if let Ok(o) = api::call::<OpenView>(
                "open_project",
                json!({ "project_dir": project_dir, "mode": "readonly" }),
            )
            .await
                && self.project_dir().as_deref() == Some(o.project_dir.as_str())
            {
                self.project.set(Some(o.project.clone()));
                self.disk.set_value(Some(o.project.clone()));
                crate::editor::set_files(&o.files);
                self.open.set(Some(o));
                self.save.set(Save::Saved);
                self.refresh_preview(Refresh::External).await;
            }
        });
    }

    /// Saves what is pending, then closes the package and releases its lock. `false` when
    /// something could not be saved and the packager chose to stay.
    pub async fn close_package(self) -> bool {
        if !self.may_leave("Close without saving").await {
            return false;
        }
        // What was given up goes with the package.
        self.take_notes();
        self.remember_step();
        let _ = api::run("close_project", api::None {}).await;
        self.open.set(None);
        self.project.set(None);
        self.save.set(Save::Saved);
        self.preview.set(None);
        self.clear_history();
        self.catalog_follows();
        true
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

    /// Reads the files `wanted` (role and name) as the last build wrote them, for the
    /// Changes tab of the Build step.
    pub fn load_built_files(self, wanted: Vec<(String, String)>) {
        let Some(dir) = self.project_dir() else {
            return;
        };
        let files: Vec<_> = wanted
            .iter()
            .map(|(role, name)| json!({ "role": role, "name": name }))
            .collect();
        spawn_local(async move {
            let r = api::call::<BuiltFiles>(
                "built_files",
                json!({ "project_dir": dir.clone(), "files": files }),
            )
            .await;
            if self.project_dir().as_deref() == Some(dir.as_str()) {
                self.built_files.set(Some((wanted, r)));
            }
        });
    }

    /// Reads what the last build left in Release. `opening`: the package was just opened,
    /// and a release built from the project as it is on disk counts as up to date.
    pub fn load_release(self, opening: bool) {
        let Some(dir) = self.project_dir() else {
            return;
        };
        let on_disk = self.project.get_untracked();
        spawn_local(async move {
            if let Ok(i) =
                api::call::<PublishInfo>("publish_info", json!({ "project_dir": dir })).await
                && self.project_dir().as_deref() == Some(dir.as_str())
            {
                if opening
                    && i.release_current == Some(true)
                    && self.built.with_untracked(Option::is_none)
                {
                    self.built.set(on_disk);
                }
                self.release.set(Some(i));
            }
        });
    }

    /// Saves what is pending, then closes the window; while a long operation runs, after
    /// asking.
    pub fn quit(self) {
        if self.busy().is_none() {
            self.quit_now();
            return;
        }
        // The window waits for the answer instead of closing on its own after a while.
        spawn_local(async move {
            let _ = api::run("close_wait", api::None {}).await;
        });
        self.when_idle(
            "Close adtwrap",
            "Closing adtwrap",
            "breaks it off unfinished.",
            "Close anyway",
            move || self.quit_now(),
        );
    }

    fn quit_now(self) {
        spawn_local(async move {
            // The window closes on its own after a while. Not while something is saved or
            // asked about: a share that is away takes its time to say so.
            if self.save.get_untracked() != Save::Saved
                || self.notes_pending.with_value(Option::is_some)
            {
                let _ = api::run("close_wait", api::None {}).await;
            }
            if !self.may_leave("Close without saving").await {
                return;
            }
            let _ = api::run("quit", api::None {}).await;
        });
    }

    /// Builds the open package, on the Build step.
    pub fn build(self) {
        if self.project_dir().is_none() {
            return;
        }
        // The step first, so a package that cannot be built still shows why.
        self.step.set(Step::Build);
        self.build_pane.set(BuildPane::Log);
        spawn_local(async move {
            if self.ask_sign_in(false).await {
                return;
            }
            self.build_now().await;
        });
    }

    /// Builds, then tests the build in Windows Sandbox with the test choices, on the Test
    /// step. A failed build goes to Build, unless another step was chosen meanwhile.
    pub fn build_and_test(self) {
        if self.project_dir().is_none() {
            return;
        }
        self.step.set(Step::Test);
        self.test_pane.set(TestPane::Log);
        let dir = self.project_dir();
        self.test_after_build.set(true);
        spawn_local(async move {
            if self.ask_sign_in(true).await {
                self.test_after_build.set(false);
                return;
            }
            let built = self.build_now().await;
            // Cancelled while it was building: the build is kept, the test is not started.
            let test = self.test_after_build.get_untracked();
            self.test_after_build.set(false);
            if built && test {
                self.test(true);
            } else if built {
                self.note("Built; the test was cancelled before it started".to_string());
            } else if self.step.get_untracked() == Step::Test && self.project_dir() == dir {
                self.step.set(Step::Build);
            }
        });
    }

    /// Opens the SignServer sign-in dialog when the company signs with SignServer and no
    /// sign-in is waiting; whether it did. Its OK starts the build (and test) again.
    async fn ask_sign_in(self, test: bool) -> bool {
        let Some(dir) = self.project_dir() else {
            return false;
        };
        // A package with errors stops before signing: build it at once, so the errors show
        // without asking for a password first.
        let waiting = |s: &Option<SignIn>| s.as_ref().is_some_and(|s| s.project_dir == dir);
        if self.sign_in.with_value(waiting) || self.counts().0 > 0 {
            return false;
        }
        self.sign_in.set_value(None);
        match api::call::<Option<String>>("sign_in_needed", json!({ "project_dir": dir })).await {
            Ok(Some(url)) => {
                self.modal.set(Modal::SignIn {
                    project_dir: dir,
                    url,
                    test,
                });
                true
            }
            Ok(None) => false,
            Err(why) => {
                self.build_result.set(Some(Err(why)));
                self.note("Not built".to_string());
                true
            }
        }
    }

    /// Saves what is waiting, then builds; whether it built. It never changes the step.
    pub async fn build_now(self) -> bool {
        // Taken first: a build that stops before it starts leaves no password behind.
        let sign_in = self.sign_in.try_update_value(Option::take).flatten();
        let Some(dir) = self.project_dir() else {
            return false;
        };
        if self.read_only() {
            self.say("The package is open read-only");
            return false;
        }
        if self.building.get_untracked() {
            return false;
        }
        self.building.set(true);
        self.build_timer.start();
        self.build_log.set(Vec::new());
        self.build_result.set(None);
        // Whatever is still waiting to be saved goes first.
        self.save_now().await;
        // A build reads the project from disk: after a failed save it would build an older
        // one than the window shows.
        if let Save::Failed(why) = self.save.get_untracked() {
            self.build_timer.stop();
            self.build_result.set(Some(Err(format!(
                "Not built: the latest changes could not be saved ({why})."
            ))));
            self.building.set(false);
            self.note("Not built: the latest changes could not be saved".to_string());
            return false;
        }
        let snapshot = self.project.get_untracked();
        let note = self.build_note.get_untracked();
        let name = self.package_name();
        // Typed for this package and this address, and used for no other.
        let sign_in = sign_in
            .filter(|s| s.project_dir == dir)
            .map(|s| json!({ "url": s.url, "user": s.user, "password": s.password }));
        let r = api::call::<BuildReport>(
            "build",
            json!({ "project_dir": dir.clone(), "note": note, "sign_in": sign_in }),
        )
        .await;
        let took = self.build_timer.stop();
        match &r {
            Ok(b) if b.warnings.is_empty() => {
                self.note(format!("Built {} in {took}", b.package_name))
            }
            Ok(b) => self.note(format!(
                "Built {} with {} warning(s) in {took}",
                b.package_name,
                b.warnings.len()
            )),
            Err(_) => self.note(format!("The build of {name} failed after {took}")),
        }
        let built = r.is_ok();
        self.building.set(false);
        self.check_index();
        // Another package was opened meanwhile: the answer is not about the one on screen.
        if self.project_dir().as_deref() != Some(dir.as_str()) {
            return false;
        }
        self.build_log
            .update(|l| l.push(format!("adtwrap: finished in {took}")));
        self.build_result.set(Some(r));
        // Release changed, or the failed build left it as it was.
        self.load_release(false);
        self.built_files.set(None);
        if built {
            self.built.set(snapshot);
            // The line is in the changelog now; the next build gets its own.
            self.build_note.set(String::new());
            // The build wrote new documents; list them.
            self.reload();
        }
        built
    }

    /// Tests the built package with the test choices, on the Test step. `sandbox`: in
    /// Windows Sandbox, whatever the choice was (the title bar, the menus).
    pub fn test(self, sandbox: bool) {
        self.step.set(Step::Test);
        let Some(dir) = self.project_dir() else {
            return;
        };
        if self.read_only() {
            self.say("The package is open read-only");
            return;
        }
        if self.test_running.get_untracked() {
            self.say("A test is still running");
            return;
        }
        if sandbox {
            self.test_choices.place.set("sandbox".into());
        }
        // On this computer the installer runs for real, with administrator rights.
        if self.test_choices.place.get_untracked() == "local" {
            self.confirm_final(
                "Test on this computer",
                "The package is installed (and uninstalled, as the steps say) on this computer, with administrator rights. Windows Sandbox or a test machine keeps this computer as it is.",
                "Install here",
                move || self.run_test(dir.clone()),
            );
        } else {
            self.run_test(dir);
        }
    }

    fn run_test(self, dir: String) {
        let opts = crate::steps::test_options(self);
        let name = self.package_name();
        self.test_running.set(true);
        self.test_timer.start();
        self.test_log.set(Vec::new());
        self.test_error.set(None);
        // The pane beside the Test step follows the run.
        self.test_pane.set(TestPane::Log);
        spawn_local(async move {
            let r = api::call::<Vec<TestRun>>(
                "run_test",
                json!({ "project_dir": dir.clone(), "opts": opts }),
            )
            .await;
            let took = self.test_timer.stop();
            match &r {
                Ok(r) => self.note(format!(
                    "{name}: {} ({took})",
                    crate::steps::test_summary(r)
                )),
                Err(e) => self.note(format!("{name}: {e} ({took})")),
            }
            self.test_running.set(false);
            // Another package was opened meanwhile: its Test step does not show this run.
            if self.project_dir().as_deref() == Some(dir.as_str()) {
                self.test_log.update(|l| {
                    if let Err(e) = &r {
                        l.push(format!("adtwrap: failed: {e}"));
                    }
                    l.push(format!("adtwrap: finished in {took}"));
                });
                // A recorded run is shown; a failure stays with the log that says why.
                if r.is_ok() {
                    self.test_pick.set(None);
                    self.test_pane.set(TestPane::Details);
                }
                self.test_error.set(r.err());
            }
            self.load_tests();
            // The package tree shows how the last test went.
            self.check_index();
        });
    }

    /// The New package dialog, once there is a company to put it in.
    pub fn new_package(self) {
        let has_company = self.info.with_untracked(|i| {
            i.as_ref()
                .is_some_and(|i| i.settings.active_company.is_some())
        });
        if has_company {
            self.modal.set(Modal::NewPackage {
                installer: None,
                vendor: None,
            });
        } else {
            self.say("Find or create a company first: Settings › Company");
        }
    }

    /// The New version dialog for the package open.
    pub fn new_version(self) {
        let Some(project_dir) = self.project_dir() else {
            return;
        };
        let from = self
            .project
            .with_untracked(|p| p.as_ref().map(|p| p.app.version.clone()))
            .unwrap_or_default();
        self.modal.set(Modal::NewVersion { project_dir, from });
    }

    /// "7-Zip 24.09", for messages that outlive the package being open.
    pub fn package_name(&self) -> String {
        self.project
            .with_untracked(|p| {
                p.as_ref()
                    .map(|p| format!("{} {}", p.app.name, p.app.version))
            })
            .unwrap_or_default()
    }

    /// Takes the icon from a PNG, ICO, EXE or MSI; `None` asks for the file.
    pub fn set_icon(self, source: Option<String>) {
        let Some(dir) = self.project_dir() else {
            return;
        };
        if self.read_only() {
            self.say("The package is open read-only");
            return;
        }
        spawn_local(async move {
            let src = match source {
                Some(s) => s,
                None => match api::call::<Option<String>>("pick_file", json!({ "kind": "icon" }))
                    .await
                {
                    Ok(Some(s)) => s,
                    _ => return,
                },
            };
            match api::call::<String>("set_icon", json!({ "project_dir": dir, "source": src }))
                .await
            {
                Ok(url) => {
                    self.open.update(|o| {
                        if let Some(o) = o {
                            o.icon = Some(url)
                        }
                    });
                    self.edit_at("app.icon", |p| {
                        p.app.icon = Some("Assets/AppIcon.png".into())
                    });
                    self.say("The icon is replaced");
                }
                Err(e) => self.say(e),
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

/// The key marked `data-key` that shows `location` best: the same key, else the longest
/// key the location is inside (`install[3]` for `install[3].params.Path`), else the first
/// key inside the location.
fn best_key<'a>(location: &str, keys: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let inside = |outer: &str, inner: &str| {
        inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
    };
    let keys: Vec<&str> = keys.into_iter().collect();
    keys.iter()
        .copied()
        .filter(|k| inside(k, location))
        .max_by_key(|k| k.len())
        .or_else(|| keys.iter().copied().find(|k| inside(location, k)))
}

/// Scrolls to the field of `location` in the step panel, focuses it and marks it for a
/// moment.
fn focus_field(location: &str) {
    use wasm_bindgen::JsCast;
    let Some(list) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.query_selector_all(".panel [data-key]").ok())
    else {
        return;
    };
    let elements: Vec<(String, web_sys::HtmlElement)> = (0..list.length())
        .filter_map(|i| list.item(i))
        .filter_map(|n| n.dyn_into::<web_sys::HtmlElement>().ok())
        .map(|e| (e.get_attribute("data-key").unwrap_or_default(), e))
        .collect();
    let Some(best) = best_key(location, elements.iter().map(|(k, _)| k.as_str())) else {
        return;
    };
    let Some((_, el)) = elements.iter().find(|(k, _)| k == best) else {
        return;
    };
    // A field in a closed fold (General's More options) opens it first; its toggle event
    // keeps the fold's state.
    let mut fold = el.closest("details:not([open])").ok().flatten();
    while let Some(d) = fold {
        let _ = d.set_attribute("open", "");
        fold = d
            .parent_element()
            .and_then(|p| p.closest("details:not([open])").ok().flatten());
    }
    let opts = web_sys::ScrollIntoViewOptions::new();
    opts.set_block(web_sys::ScrollLogicalPosition::Center);
    el.scroll_into_view_with_scroll_into_view_options(&opts);
    const FIELD: &str = "input:not([type=hidden]), select, textarea, [aria-pressed=true]";
    let field = if el.matches(FIELD).unwrap_or(false) {
        Some(el.clone())
    } else {
        el.query_selector(FIELD)
            .ok()
            .flatten()
            .and_then(|f| f.dyn_into::<web_sys::HtmlElement>().ok())
    };
    if let Some(f) = field {
        let _ = f.focus();
    }
    let marked = el.clone();
    let _ = marked.class_list().remove_1("jumped");
    // Reading the layout restarts the animation when the same field is marked again.
    let _ = marked.offset_width();
    let _ = marked.class_list().add_1("jumped");
    set_timeout(
        move || {
            let _ = marked.class_list().remove_1("jumped");
        },
        Duration::from_millis(1800),
    );
}

/// The company.toml path (`sccm.site_code`) of the company field that has the focus, as its
/// `data-co-path` names it.
fn focused_company_field() -> Option<String> {
    web_sys::window()?
        .document()?
        .active_element()?
        .get_attribute("data-co-path")
}

/// The value at `path` (`intune.tenant_id`) in a company's config.
fn value_at<'a>(v: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    path.split('.').try_fold(v, |v, k| v.get(k))
}

/// Puts `value` at `path` in a company's config; `None` removes it.
fn set_value_at(v: &mut serde_json::Value, path: &str, value: Option<serde_json::Value>) {
    let (parents, last) = match path.rsplit_once('.') {
        Some((p, l)) => (Some(p), l),
        None => (None, path),
    };
    let mut cur = v;
    for k in parents.into_iter().flat_map(|p| p.split('.')) {
        if !cur.get(k).is_some_and(serde_json::Value::is_object) {
            if value.is_none() {
                return;
            }
            cur[k] = json!({});
        }
        cur = &mut cur[k];
    }
    match value {
        Some(x) => cur[last] = x,
        None => {
            if let Some(o) = cur.as_object_mut() {
                o.remove(last);
            }
        }
    }
}

/// Waits `ms` milliseconds without blocking the window.
pub(crate) async fn pause(ms: i32) {
    let wait = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(wait).await;
}

/// Adds `p` to a history, dropping the oldest beyond [`HISTORY`].
fn push_bounded(list: &mut Vec<Project>, p: Project) {
    list.push(p);
    if list.len() > HISTORY {
        list.remove(0);
    }
}

/// The local-storage key for General's fold.
const GENERAL_MORE: &str = "adtwrap.general.more";

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

fn stored_flag(key: &str) -> bool {
    storage()
        .and_then(|s| s.get_item(key).ok().flatten())
        .is_some_and(|v| v == "1")
}

fn store_flag(key: &str, on: bool) {
    if let Some(s) = storage() {
        let _ = s.set_item(key, if on { "1" } else { "0" });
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
    // The script editors are drawn by Monaco, which takes its colours from a theme of its
    // own, made from the stylesheet as it is now.
    crate::editor::refresh_theme();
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

    #[test]
    fn variant_problems_go_to_source_or_detection() {
        assert_eq!(Step::owning("variants[1]"), Step::Source);
        assert_eq!(Step::owning("variants[1].language"), Step::Source);
        assert_eq!(
            Step::owning("variants[0].detection[2].key"),
            Step::Detection
        );
        assert_eq!(Step::owning("install[3].variant"), Step::Actions);
        assert_eq!(Step::owning("prerequisites[0].detection[1]"), Step::Actions);
        assert_eq!(Step::owning("requirements"), Step::Publish);
        assert_eq!(Step::owning("dependencies[1].package"), Step::Publish);
        assert_eq!(Step::owning("configmgr.supersedes[0]"), Step::Publish);
    }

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

    /// A field being edited keeps the value it was read with when the company is read
    /// again: put back, or taken out when it had none.
    #[test]
    fn a_held_company_field_keeps_its_value() {
        let mut fresh = json!({ "sccm": { "site_code": "A01" }, "intune": { "tenant_id": "t" } });
        set_value_at(&mut fresh, "sccm.site_code", Some(json!("P01")));
        assert_eq!(value_at(&fresh, "sccm.site_code"), Some(&json!("P01")));
        set_value_at(&mut fresh, "intune.tenant_id", None);
        assert_eq!(value_at(&fresh, "intune.tenant_id"), None);
        assert_eq!(value_at(&fresh, "intune"), Some(&json!({})));
        // A table the fresh read does not have is made for a value, not for a removal.
        set_value_at(&mut fresh, "signing.method", None);
        assert_eq!(value_at(&fresh, "signing"), None);
        set_value_at(&mut fresh, "features.workspaceone", Some(json!(true)));
        assert_eq!(
            value_at(&fresh, "features.workspaceone"),
            Some(&json!(true))
        );
        set_value_at(&mut fresh, "psadt_version", Some(json!("4.1.8")));
        assert_eq!(value_at(&fresh, "psadt_version"), Some(&json!("4.1.8")));
    }

    #[test]
    fn the_company_decides_a_tool_it_has_set() {
        let own = Features {
            intune: true,
            sccm: false,
            workspaceone: false,
        };
        let company = CompanyFeatures {
            intune: None,
            sccm: None,
            workspaceone: Some(true),
        };
        assert_eq!(
            company.over(own),
            Features {
                intune: true,
                sccm: false,
                workspaceone: true
            }
        );
        let view = |config: serde_json::Value| CompanyView {
            name: "Contoso".into(),
            root: String::new(),
            config,
            templates: Vec::new(),
            template_info: Vec::new(),
            legacy_defaults: false,
            pfx_password_set: false,
            writable: true,
            linked: false,
            templates_problem: None,
        };
        let v = view(json!({ "features": { "sccm": false }, "psadt_version": " 4.1.7 " }));
        assert_eq!(v.choices().features.get("sccm"), Some(false));
        assert_eq!(v.choices().psadt(), Some("4.1.7"));
        // Blank is not a version; a company.toml without the fields decides nothing.
        let v = view(json!({ "psadt_version": "" }));
        assert_eq!(v.choices().psadt(), None);
        assert_eq!(view(json!({})).choices(), CompanyChoices::default());
    }

    #[test]
    fn a_location_finds_the_field_that_holds_it() {
        let keys = [
            "app.vendor",
            "install[3]",
            "per_user.installer",
            "per_user.registry[0]",
        ];
        assert_eq!(best_key("app.vendor", keys), Some("app.vendor"));
        assert_eq!(best_key("install[3].params.Path", keys), Some("install[3]"));
        assert_eq!(
            best_key("per_user.installer.file", keys),
            Some("per_user.installer")
        );
        // Not by a key that merely starts the same.
        assert_eq!(best_key("install[30]", keys), None);
        // A location around fields goes to the first of them.
        assert_eq!(best_key("per_user", keys), Some("per_user.installer"));
        assert_eq!(best_key("detection[0]", keys), None);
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
