//! The frame: title bar, the three views, the status bar, modals and the toast.

use adtwrap_types::Severity;
use leptos::prelude::*;

use crate::api;
use crate::dto::LockLost;
use crate::menu::ContextMenu;
use crate::modals::Modals;
use crate::script::ScriptPane;
use crate::settings::SettingsView;
use crate::start::StartView;
use crate::state::{Ctx, Modal, Save, Step, View, ctx};
use crate::steps::{Outcome, Rail, StepPanel, outcome};
use crate::widgets::app_icon;

#[component]
pub fn App() -> impl IntoView {
    let c = Ctx::new();
    provide_context(c);
    c.load_info();
    c.start_clock();

    api::listen::<Vec<String>>("file-dropped", move |paths| dropped(c, paths));
    // A line about a package that is no longer open (its build went on after another was
    // opened) is not shown in this one's log.
    let log_to = move |log: RwSignal<Vec<String>>, l: crate::dto::LogLine| {
        if c.project_dir()
            .is_some_and(|d| d.eq_ignore_ascii_case(&l.project_dir))
        {
            log.update(|lines| lines.push(l.line));
        }
    };
    api::listen::<crate::dto::LogLine>("build-log", move |l| log_to(c.build_log, l));
    api::listen::<crate::dto::LogLine>("test-log", move |l| log_to(c.test_log, l));
    api::listen::<crate::dto::LogLine>("publish-log", move |l| log_to(c.publish_log, l));
    api::listen::<crate::dto::UploadProgress>("intune-progress", move |p| {
        c.intune_upload.set(Some((p.done, p.total)))
    });
    // How PowerShell Editor Services stands, from the editor bridge; why it cannot run goes
    // into the activity list.
    let _ = window_event_listener_untyped("adt-lsp-status", move |e| {
        let detail = js_sys::Reflect::get(&e, &"detail".into()).unwrap_or_default();
        let field = |k: &str| {
            js_sys::Reflect::get(&detail, &k.into())
                .ok()
                .and_then(|v| v.as_string())
                .unwrap_or_default()
        };
        let (state, reason) = (field("state"), field("reason"));
        if state == "unavailable" && c.lsp.with_untracked(|(_, r)| *r != reason) {
            c.log(format!("PowerShell Editor Services: {reason}"));
        }
        c.lsp.set((state, reason));
    });
    // Someone took the open package over: this window turns read-only.
    api::listen::<LockLost>("lock-lost", move |l| c.lock_lost(l.project_dir, l.held_by));
    // Closing the window: what is still waiting is saved first, then the window closes.
    api::listen::<()>("close-requested", move |()| c.quit());
    // Back in the window: what colleagues changed meanwhile is read again. The window's
    // own focus event and the page's both say so; `window_focused` takes one of them.
    api::listen::<serde_json::Value>("tauri://focus", move |_| c.window_focused());
    let _ = window_event_listener(leptos::ev::focus, move |_| c.window_focused());
    let _ = window_event_listener(leptos::ev::visibilitychange, move |_| {
        let visible = document().visibility_state() == web_sys::VisibilityState::Visible;
        if visible {
            c.window_focused();
        }
    });
    // The active company's settings, read again when another company becomes active.
    let active = Memo::new(move |_| {
        c.info
            .with(|i| i.as_ref().and_then(|i| i.settings.active_company.clone()))
    });
    Effect::new(move |_| {
        let name = active.get();
        let same = c
            .company
            .with_untracked(|v| v.as_ref().map(|v| &v.name) == name.as_ref());
        if !same {
            c.company.set(None);
            c.company_error.set(None);
            c.company_field_errors.set(Vec::new());
            c.company_newer.set(false);
            // Another company: its extension module's functions are the steps' now.
            if name.is_some() {
                c.load_catalog();
            }
        }
        c.load_company(false);
    });
    // What the company decides for everyone changes what a build writes: the preview, the
    // release read for Publish and the toolkit's catalog follow.
    let choices = Memo::new(move |_| (c.features(), c.psadt_version()));
    Effect::new(move |was: Option<(crate::dto::Features, String)>| {
        let now = choices.get();
        if let Some(was) = was
            && was != now
        {
            if was.1 != now.1 {
                c.load_catalog();
            }
            if c.project_dir().is_some() {
                c.load_release(false);
                leptos::task::spawn_local(async move {
                    c.refresh_preview(crate::state::Refresh::External).await
                });
            }
        }
        now
    });
    // The package open and its step are noted, so the next start can open them again. A
    // package closed on purpose is not reopened.
    let open_dir = Memo::new(move |_| c.open.with(|o| o.as_ref().map(|o| o.project_dir.clone())));
    Effect::new(move |was_open: Option<bool>| {
        let step = c.step.get();
        let dir = open_dir.get();
        let is_open = dir.is_some();
        if is_open || was_open == Some(true) {
            let args =
                serde_json::json!({ "project_dir": dir, "step": is_open.then(|| step.key()) });
            leptos::task::spawn_local(async move {
                let _ = api::run("recent_note", args).await;
            });
        }
        is_open
    });

    let classes = move || {
        let f = c.features();
        let mut s = String::from("app");
        if !f.intune {
            s.push_str(" no-intune");
        }
        if !f.sccm {
            s.push_str(" no-sccm");
        }
        if !f.workspaceone {
            s.push_str(" no-workspaceone");
        }
        s
    };

    view! {
        <div class=classes>
            <TitleBar />
            <main class="main">
                {move || match c.view.get() {
                    View::Start => view! { <StartView /> }.into_any(),
                    View::Settings => view! { <SettingsView /> }.into_any(),
                    View::Editor => view! { <EditorView /> }.into_any(),
                }}
            </main>
            <StatusBar />
        </div>
        <Modals />
        <ContextMenu />
        <ActivityList />
        <div class="toasts" class:beside=move || c.activity_open.get()>
            // An error stays until it is closed; messages come and go above it.
            {move || c.toast.get().map(|t| view! {
                <div class="toast" role="status" aria-live="polite">
                    <span>{t.text}</span>
                    {t.undo.then(|| view! {
                        <button class="linkbtn" type="button" title="Take the change back"
                            on:click=move |_| c.toast_undone()>"Undo"</button>
                    })}
                </div>
            })}
            {move || c.alert.get().map(|text| view! {
                <div class="toast err" role="alert">
                    <span>{text}</span>
                    <button class="linkbtn" type="button" aria-label="Close the message" title="Close (also kept under Activity)"
                        on:click=move |_| c.alert.set(None)>"✕"</button>
                </div>
            })}
        </div>
    }
}

/// A file dropped on the window: an installer starts a package (or a version of one the
/// company has), a `.reg` goes to the step that imports it, an image becomes the icon.
fn dropped(c: Ctx, paths: Vec<String>) {
    let ext = |p: &str| {
        p.rsplit_once('.')
            .map(|(_, x)| x.to_ascii_lowercase())
            .unwrap_or_default()
    };
    let Some(path) = paths.into_iter().find(|p| {
        matches!(
            ext(p).as_str(),
            "msi" | "exe" | "msix" | "msixbundle" | "appx" | "appxbundle" | "reg" | "png" | "ico"
        )
    }) else {
        c.say("Drop an installer (MSI, MSIX or EXE), a .reg file or an icon (PNG or ICO)");
        return;
    };
    let editing = c.view.get_untracked() == View::Editor && c.project_dir().is_some();
    match ext(&path).as_str() {
        "msi" | "exe" | "msix" | "msixbundle" | "appx" | "appxbundle" => {
            let has_company = c.info.with_untracked(|i| {
                i.as_ref()
                    .is_some_and(|i| i.settings.active_company.is_some())
            });
            if has_company {
                c.modal.set(Modal::NewPackage {
                    installer: Some(path),
                    vendor: None,
                });
            } else {
                c.say("Find or create a company first: Settings › Company");
            }
        }
        "reg" => {
            let step = c.step.get_untracked();
            if editing && matches!(step, Step::Actions | Step::PerUser) {
                if c.read_only() {
                    c.say("The package is open read-only");
                } else {
                    c.dropped.set(Some(path));
                }
            } else {
                c.say("Drop a .reg file on the Actions or Per user step to import it there");
            }
        }
        _ => {
            if c.project_dir().is_some() {
                c.set_icon(Some(path));
            } else {
                c.say("Open a package to give it this icon");
            }
        }
    }
}

/// The activity list: the session's important messages, from the bell in the status bar.
#[component]
fn ActivityList() -> impl IntoView {
    let c = ctx();
    let close = move || c.activity_open.set(false);
    move || {
        c.activity_open.get().then(|| {
            let items = move || {
                let list = c.activity.get();
                if list.is_empty() {
                    return view! { <li class="empty">"Nothing yet. Builds, tests, imports and changes to Install for (General) are listed here."</li> }.into_any();
                }
                list.into_iter()
                    .rev()
                    .map(|a| view! { <li><span class="time">{a.time}</span><span>{a.text}</span></li> })
                    .collect_view()
                    .into_any()
            };
            view! {
                <div class="menu-shade" on:mousedown=move |_| close()></div>
                <section class="activity" role="dialog" aria-label="Activity">
                    <header><b>"Activity"</b><span class="hint">"this session"</span><span class="spacer"></span>
                        <button class="btn small" type="button" title="Empty the list" prop:disabled=move || c.activity.with(Vec::is_empty)
                            on:click=move |_| c.activity.set(Vec::new())>"Clear"</button>
                        <button class="btn ghost small" type="button" aria-label="Close" title="Close (Esc)" on:click=move |_| close()>"✕"</button>
                    </header>
                    <ul>{items}</ul>
                </section>
            }
        })
    }
}

#[component]
fn TitleBar() -> impl IntoView {
    let c = ctx();
    let companies = move || {
        c.info
            .with(|i| i.as_ref().map(|i| i.settings.companies.clone()))
            .unwrap_or_default()
    };
    let active = move || {
        c.info
            .with(|i| i.as_ref().and_then(|i| i.settings.active_company.clone()))
            .unwrap_or_default()
    };
    let switch = move |ev: leptos::ev::Event| {
        // The list shows the active company until the switch happens: it may be asked
        // about first, and not happen.
        let el = event_target::<web_sys::HtmlSelectElement>(&ev);
        let name = el.value();
        el.set_value(&active());
        c.use_company(name, true);
    };
    let chip = move || {
        c.project.with(|p| {
            p.as_ref().map(|p| {
                let icon = c.open.with(|o| o.as_ref().and_then(|o| o.icon.clone()));
                let title = format!("{} {}", p.app.name, p.app.version);
                let sub = format!(
                    "{} · {} · rev {}",
                    p.app.vendor,
                    p.app.arch.as_str(),
                    p.app.revision
                );
                view! {
                    <button class="chip" type="button" style="align-items:center" title="Back to the package (right-click for more)"
                        on:click=move |_| c.view.set(View::Editor)
                        on:contextmenu=move |ev| crate::menu::show(&ev, crate::steps::package_menu(c))>
                        {app_icon(icon, p.app.name.clone(), "sm")}
                        <b>{title}</b><span class="chip-sub">{sub}</span>
                    </button>
                    // Saves, releases the package's lock for others and goes back to the packages.
                    <button class="chip-close" type="button" title="Close the package (saves it and lets others open it)"
                        aria-label="Close the package"
                        on:click=move |_| {
                            leptos::task::spawn_local(async move { c.close_package().await });
                            c.view.set(View::Start);
                        }>"✕"</button>
                }
            })
        })
    };
    let has_project = move || c.project.with(Option::is_some);
    let editable = move || c.project.with(Option::is_some) && !c.read_only();
    view! {
        <header class="titlebar">
            <div class="brand"><span class="glyph">">_"</span>"adtwrap"</div>
            <Show when=move || !companies().is_empty()>
                <div class="company">
                    <label for="company">"Company"</label>
                    <select id="company" prop:value=active on:change=switch>
                        {move || companies().into_iter().map(|co| {
                            let n = co.name.clone();
                            let sel = n == active();
                            let v = n.clone(); view! { <option value=v selected=sel>{n}</option> }
                        }).collect_view()}
                    </select>
                </div>
            </Show>
            {chip}
            <span class="spacer"></span>
            <Show when=editable>
                <div class="undo" role="group" aria-label="Undo and redo">
                    <button class="btn ghost" type="button" aria-label="Undo" title="Undo (Ctrl+Z)"
                        prop:disabled=move || c.undo_depth.get().0 == 0 on:click=move |_| c.undo()>"↶"</button>
                    <button class="btn ghost" type="button" aria-label="Redo" title="Redo (Ctrl+Shift+Z or Ctrl+Y)"
                        prop:disabled=move || c.undo_depth.get().1 == 0 on:click=move |_| c.redo()>"↷"</button>
                </div>
            </Show>
            <button class="btn" type="button" title="The company's packages (Ctrl+O searches them)" on:click=move |_| c.view.set(View::Start)>"Packages"</button>
            <button class="btn" type="button" title="New package (Ctrl+N)" on:click=move |_| c.new_package()>"New package…"</button>
            <Show when=has_project>
                <button class="btn" type="button" on:click=move |_| c.validate()>"Validate"</button>
                // Not a primary: the step on screen has its own button that goes ahead.
                <button class="btn" type="button" title=move || build_title(c) prop:disabled=move || c.building.get() || c.read_only()
                    on:click=move |_| { c.view.set(View::Editor); c.build() }>
                    {move || match c.running_for(c.build_timer) { Some(t) => format!("Building… {t}"), None => "Build".into() }}</button>
                <button class="btn" type="button" prop:disabled=move || c.building.get() || c.test_running.get() || c.read_only()
                    title=move || build_test_title(c)
                    on:click=move |_| { c.view.set(View::Editor); c.build_and_test() }>
                    {move || match c.running_for(c.test_timer) { Some(t) => format!("Testing… {t}"), None => "Build and test".into() }}</button>
            </Show>
            <button class="btn ghost" type="button" aria-label="Settings" title="Settings" on:click=move |_| c.view.set(View::Settings)>"⚙"<span class="tb-label">" Settings"</span></button>
        </header>
    }
}

/// The tooltip of Build: what it does, or why it is off.
pub fn build_title(c: Ctx) -> &'static str {
    if c.read_only() {
        "The package is open read-only, so it cannot be built here"
    } else if c.building.get() {
        "A build is running"
    } else {
        "Build (Ctrl+B)"
    }
}

/// The tooltip of Build and test: what it does, or why it is off.
pub fn build_test_title(c: Ctx) -> &'static str {
    if c.read_only() {
        "The package is open read-only, so it cannot be built here"
    } else if c.building.get() {
        "A build is running"
    } else if c.test_running.get() {
        "A test is running"
    } else {
        "Builds, then runs the test in Windows Sandbox with the choices on the Test step (Ctrl+Shift+B)"
    }
}

/// Opens the package in `dir` for editing, taking the lock from `holder`, after asking.
pub fn take_over(c: Ctx, dir: String, holder: Option<crate::dto::LockInfo>) {
    let text = match holder {
        Some(h) => format!(
            "{} has this package open on {} since {}. Their window turns read-only, and what they have not saved yet is not written. Better ask them to close it first.",
            h.user,
            h.machine,
            h.since_short()
        ),
        None => "Nobody holds the lock now; the package opens for editing here.".into(),
    };
    c.confirm_final("Take over the lock", text, "Take over", move || {
        c.open_package(dir.clone(), "takeover")
    });
}

#[component]
fn EditorView() -> impl IntoView {
    let c = ctx();
    view! {
        <Show when=move || c.project.with(Option::is_some)
            fallback=|| view! { <div class="empty-state"><div><p>"No package is open. Pick one under Packages."</p></div></div> }>
            <div class="view editor">
                <Rail />
                <div class="panel" id="step-panel" role="tabpanel"
                    aria-labelledby=move || format!("step-{}", c.step.get().key())>
                    {move || c.open.with(|o| o.as_ref().filter(|o| o.read_only).map(|o| {
                        let who = o.held_by.as_ref().map(|h| format!("{} on {} since {}", h.user, h.machine, h.since_short()))
                            // None: opened read-only by choice, no lock to read, or its file was
                            // busy a moment ago (a share that is slow to let go of it).
                            .unwrap_or_else(|| "Opened without the lock; Take over lock opens it for editing here".into());
                        let dir = o.project_dir.clone();
                        let holder = o.held_by.clone();
                        view! {
                            <div class="readonly-banner">
                                <span class="badge warn" title="Fields and buttons that change the package are off until the lock is yours">"Read-only"</span>
                                <span class="hint">{who}</span>
                                <button class="btn small" type="button" on:click=move |_| take_over(c, dir.clone(), holder.clone())>"Take over lock"</button>
                            </div>
                        }
                    }))}
                    <StepPanel />
                </div>
                <ScriptPane />
            </div>
        </Show>
    }
}

/// Copies `path` (written only, never read back) and says so.
fn copy_path(c: Ctx, path: String) {
    if path.is_empty() {
        return;
    }
    crate::menu::copy(path.clone());
    c.say(format!("Copied {path}"));
}

#[component]
fn StatusBar() -> impl IntoView {
    let c = ctx();
    let path = move || {
        c.open
            .with(|o| o.as_ref().map(|o| o.project_dir.clone()))
            .or_else(|| c.index.with(|i| i.as_ref().map(|i| i.root.clone())))
            .unwrap_or_default()
    };
    let psadt = move || {
        c.preview
            .with(|p| p.as_ref().map(|p| format!("PSADT {}", p.psadt_version)))
            .or_else(|| {
                let v = c.psadt_version();
                (!v.is_empty()).then(|| format!("PSADT {v}"))
            })
    };
    let template = move || {
        c.preview
            // "builtin" is no template: the toolkit's own settings, as General names it.
            .with(|p| {
                p.as_ref().map(|p| match p.template.as_str() {
                    "builtin" | "" => "no template".to_string(),
                    t => format!("template {t}"),
                })
            })
    };
    // PowerShell Editor Services, once a script editor has started it.
    let lsp = move || {
        c.lsp.with(|(state, reason)| {
            let (class, text, title) = match state.as_str() {
                "starting" => ("", "PSES starting…", "PowerShell Editor Services is starting: completion, hover and problems in the script editors. Until it is ready they complete from the PSADT catalog.".to_string()),
                "ready" => ("ok", "PSES ready", "PowerShell Editor Services runs: completion, hover and problems in the script editors.".to_string()),
                "unavailable" => ("w", "PSES unavailable", format!("PowerShell Editor Services: {reason}")),
                _ => return None,
            };
            Some(view! { <span class=class title=title>{text}</span> })
        })
    };
    let save = move || match c.save.get() {
        Save::Saved => view! { <span class="save-state">"saved"</span> }.into_any(),
        Save::Pending => view! { <span class="save-state">"saving…"</span> }.into_any(),
        Save::Failed(e) => {
            let t = e.clone();
            view! { <span class="save-state err" title=t>"not saved: "{e}</span> }.into_any()
        }
    };
    // A count goes to the first problem of its kind; the Build step lists them all.
    let first = move |severity: Severity| {
        let at = c.preview.with_untracked(|p| {
            p.as_ref().and_then(|p| {
                p.diagnostics
                    .iter()
                    .find(|d| d.severity == severity)
                    .map(|d| d.location.clone())
            })
        });
        match at {
            Some(at) => c.jump(&at),
            None => {
                c.view.set(View::Editor);
                c.step.set(Step::Build);
            }
        }
    };
    let tested = move || {
        if c.test_running.get() {
            let took = c.running_for(c.test_timer).unwrap_or_default();
            return Some(("linkbtn", format!("testing… {took}")));
        }
        c.test_info
            .with(|i| i.as_ref().and_then(|i| outcome(&i.runs)))
            .map(|o| match o {
                Outcome::Passed => ("linkbtn ok", "last test passed".to_string()),
                Outcome::LeftBehind => ("linkbtn w", "last test left something behind".into()),
                Outcome::Failed => ("linkbtn e", "last test failed".into()),
            })
    };
    let tested_class = Memo::new(move |_| tested().map(|t| t.0));
    view! {
        <footer class="status">
            // Cut short to fit; a click copies the whole path, as does the right-click menu.
            // With no package or company there is no path, and no button to stop on with Tab.
            <button class="path" type="button" hidden=move || path().is_empty() title=move || format!("{} (click to copy)", path())
                on:click=move |_| copy_path(c, path())
                on:contextmenu=move |ev| {
                    let p = path();
                    crate::menu::show(&ev, vec![crate::menu::Item::new("Copy path", move || copy_path(c, p.clone()))]);
                }>{path}</button>
            <span>{psadt}</span>
            {lsp}
            <span>{template}</span>
            <Show when=move || c.project.with(Option::is_some)>
                {save}
                <span class="diag">
                    // Rebuilt when the state changes, not with each tick of the running time.
                    {move || tested_class.get().map(|class| view! {
                        <button class=class type="button" title="Show the test runs"
                            on:click=move |_| { c.view.set(View::Editor); c.step.set(Step::Test) }>
                            {move || tested().map(|t| t.1).unwrap_or_default()}</button>
                    })}
                    <button class="linkbtn e" type="button" title="Go to the first error" on:click=move |_| first(Severity::Error)>
                        {move || { let e = c.counts().0; format!("{e} error{}", if e == 1 { "" } else { "s" }) }}
                    </button>
                    <button class="linkbtn w" type="button" title="Go to the first warning" on:click=move |_| first(Severity::Warning)>
                        {move || { let w = c.counts().1; format!("{w} warning{}", if w == 1 { "" } else { "s" }) }}
                    </button>
                </span>
            </Show>
            <button class="bell" type="button" aria-haspopup="dialog"
                aria-expanded=move || c.activity_open.get().to_string()
                aria-label=move || match c.activity_unread.get() { 0 => "Activity".to_string(), n => format!("Activity, {n} new") }
                title="Activity: builds, tests, imports and other changes of this session"
                on:click=move |_| { c.activity_unread.set(0); c.activity_open.update(|o| *o = !*o) }>
                <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
                    <path fill="currentColor" d="M8 1.5a4.5 4.5 0 0 0-4.5 4.5v2.6L2.2 11h11.6l-1.3-2.4V6A4.5 4.5 0 0 0 8 1.5Zm-1.8 11a1.8 1.8 0 0 0 3.6 0Z"/>
                </svg>
                {move || match c.activity_unread.get() { 0 => None, n => Some(view! { <span class="count">{n}</span> }) }}
            </button>
        </footer>
    }
}
