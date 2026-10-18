//! The frame: title bar, the three views, the status bar, modals and the toast.

use leptos::prelude::*;

use crate::api;
use crate::dto::LockLost;
use crate::menu::ContextMenu;
use crate::modals::Modals;
use crate::script::ScriptPane;
use crate::settings::SettingsView;
use crate::start::StartView;
use crate::state::{Ctx, Modal, Save, Step, View, ctx};
use crate::steps::{Rail, StepPanel};
use crate::widgets::app_icon;

#[component]
pub fn App() -> impl IntoView {
    let c = Ctx::new();
    provide_context(c);
    c.load_info();

    // An installer dropped on the window starts a new package.
    api::listen::<Vec<String>>("file-dropped", move |paths| {
        let installer = paths.into_iter().find(|p| {
            let l = p.to_ascii_lowercase();
            l.ends_with(".msi") || l.ends_with(".exe")
        });
        if let Some(p) = installer {
            if c.info.with_untracked(|i| {
                i.as_ref()
                    .is_some_and(|i| i.settings.active_company.is_some())
            }) {
                c.modal.set(Modal::NewPackage {
                    installer: Some(p),
                    vendor: None,
                });
            } else {
                c.say("Add a company under Settings first");
            }
        }
    });
    api::listen::<String>("build-log", move |line| {
        c.build_log.update(|l| l.push(line))
    });
    api::listen::<String>("test-log", move |line| c.test_log.update(|l| l.push(line)));
    api::listen::<String>("publish-log", move |line| {
        c.publish_log.update(|l| l.push(line))
    });
    // Someone took the open package over: this window turns read-only.
    api::listen::<LockLost>("lock-lost", move |l| c.lock_lost(l.project_dir, l.held_by));
    // Closing the window: what is still waiting is saved first, then the window closes.
    api::listen::<()>("close-requested", move |()| c.quit());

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
        {move || c.toast.get().map(|t| view! { <div class="toast" role="status" aria-live="polite">{t}</div> })}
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
    let switch = move |name: String| {
        c.view.set(View::Start);
        c.selected.set(None);
        leptos::task::spawn_local(async move {
            // The package of the old company is saved and closed first.
            c.close_package().await;
            match api::call("company_use", serde_json::json!({ "name": name })).await {
                Ok(s) => {
                    c.set_settings(s);
                    c.load_index(false);
                }
                Err(e) => c.say(e),
            }
        });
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
                    <div class="chip" style="align-items:center">
                        {app_icon(icon, p.app.name.clone(), "sm")}
                        <b>{title}</b><span>{sub}</span>
                    </div>
                }
            })
        })
    };
    let has_project = move || c.project.with(Option::is_some);
    view! {
        <header class="titlebar">
            <div class="brand"><span class="glyph">">_"</span>"adtwrap"</div>
            <Show when=move || !companies().is_empty()>
                <div class="company">
                    <label for="company">"Company"</label>
                    <select id="company" on:change=move |ev| switch(event_target_value(&ev))>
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
            <button class="btn" type="button" on:click=move |_| c.view.set(View::Start)>"Packages"</button>
            <button class="btn" type="button" on:click=move |_| {
                if active().is_empty() { c.say("Add a company under Settings first") } else { c.modal.set(Modal::NewPackage { installer: None, vendor: None }) }
            }>"New package…"</button>
            <Show when=has_project>
                <button class="btn" type="button" on:click=move |_| c.validate()>"Validate"</button>
                <button class="btn primary" type="button" prop:disabled=move || c.building.get() || c.read_only()
                    on:click=move |_| { c.view.set(View::Editor); c.build() }>"Build"</button>
            </Show>
            <button class="btn ghost" type="button" aria-label="Settings" on:click=move |_| c.view.set(View::Settings)>"⚙ Settings"</button>
        </header>
    }
}

#[component]
fn EditorView() -> impl IntoView {
    let c = ctx();
    view! {
        <Show when=move || c.project.with(Option::is_some)
            fallback=|| view! { <div class="empty-state"><div><p>"No package is open. Pick one under Packages."</p></div></div> }>
            <div class="view editor">
                <Rail />
                <div class="panel">
                    {move || c.open.with(|o| o.as_ref().filter(|o| o.read_only).map(|o| {
                        let who = o.held_by.as_ref().map(|h| format!("{} on {} since {}", h.user, h.machine, h.since))
                            .unwrap_or_else(|| "nobody holds the lock".into());
                        let dir = o.project_dir.clone();
                        view! {
                            <div class="readonly-banner">
                                <span class="badge warn">"Read-only"</span>
                                <span class="hint">{who}</span>
                                <button class="btn small" type="button" on:click=move |_| c.open_package(dir.clone(), "takeover")>"Take over lock"</button>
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
                c.info.with(|i| {
                    i.as_ref()
                        .map(|i| format!("PSADT {}", i.settings.psadt.default_version))
                })
            })
    };
    let template = move || {
        c.preview
            .with(|p| p.as_ref().map(|p| format!("template {}", p.template)))
    };
    let save = move || match c.save.get() {
        Save::Saved => view! { <span class="save-state">"saved"</span> }.into_any(),
        Save::Pending => view! { <span class="save-state">"saving…"</span> }.into_any(),
        Save::Failed(e) => {
            let t = e.clone();
            view! { <span class="save-state err" title=t>"not saved: "{e}</span> }.into_any()
        }
    };
    view! {
        <footer class="status">
            <span class="path" title=path>{path}</span>
            <span>{psadt}</span>
            <span>{template}</span>
            <Show when=move || c.project.with(Option::is_some)>
                {save}
                <span class="diag">
                    <button class="linkbtn e" type="button" on:click=move |_| c.step.set(Step::Build)>
                        {move || { let e = c.counts().0; format!("{e} error{}", if e == 1 { "" } else { "s" }) }}
                    </button>
                    <button class="linkbtn w" type="button" on:click=move |_| c.step.set(Step::Build)>
                        {move || { let w = c.counts().1; format!("{w} warning{}", if w == 1 { "" } else { "s" }) }}
                    </button>
                </span>
            </Show>
        </footer>
    }
}
