//! Publish: hand the build to Configuration Manager, Intune and Workspace ONE.

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::json;

use super::head;
use crate::api;
use crate::state::ctx;

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct PublishInfo {
    intunewin: Option<String>,
    sccm_script: Option<String>,
    workspaceone: Option<Ws1Files>,
    console: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Ws1Files {
    zip: String,
    detect_script: String,
}

pub fn view() -> impl IntoView {
    let c = ctx();
    c.span.set(None);
    let info = RwSignal::new(None::<PublishInfo>);
    let log = c.publish_log;
    let running = c.publishing;
    if let Some(dir) = c.project_dir() {
        spawn_local(async move {
            match api::call::<PublishInfo>("publish_info", json!({ "project_dir": dir })).await {
                Ok(i) => info.set(Some(i)),
                Err(e) => c.say(e),
            }
        });
    }
    let sccm = move |what_if: bool| {
        let Some(dir) = c.project_dir() else { return };
        running.set(true);
        log.set(Vec::new());
        spawn_local(async move {
            match api::run(
                "publish_sccm",
                json!({ "project_dir": dir, "what_if": what_if }),
            )
            .await
            {
                Ok(()) => c.say(if what_if {
                    "Dry run finished"
                } else {
                    "Published to Configuration Manager"
                }),
                Err(e) => c.say(e),
            }
            running.set(false);
        });
    };
    let show = move |path: Option<String>| {
        move |_| {
            if let Some(p) = path.clone() {
                spawn_local(async move {
                    if let Err(e) = api::run("show_in_explorer", json!({ "path": p })).await {
                        c.say(e);
                    }
                });
            }
        }
    };
    view! {
        {head("Publish", "Hand the built package to the deployment tools. Build first; publishing uses what is in Release\\.")}
        <section class="group" data-feature="sccm">
            <h3>"Configuration Manager"</h3>
            {move || info.get().map(|i| match i.sccm_script.clone() {
                None => view! { <p class="note">"Build the package to create Release\\SCCM\\Publish-SCCM.ps1."</p> }.into_any(),
                Some(script) => view! {
                    <p class="note">"Publish-SCCM.ps1 copies the content to the company's content share, creates the application with a PSADT deployment type and the detection script, and distributes it."</p>
                    {(!i.console).then(|| view! { <p class="warn-text">"The Configuration Manager console is not installed on this machine; run the script where it is."</p> })}
                    <div class="row-actions">
                        <button class="btn" type="button" prop:disabled=move || running.get() || !i.console on:click=move |_| sccm(true)>"Dry run (WhatIf)"</button>
                        <button class="btn primary" type="button" prop:disabled=move || running.get() || !i.console || c.read_only() on:click=move |_| sccm(false)>"Publish"</button>
                        <button class="btn" type="button" on:click=show(Some(script))>"Show script"</button>
                    </div>
                }.into_any(),
            })}
            <Show when=move || !log.with(Vec::is_empty)>
                <div class="log" style="margin-top:12px">{move || log.with(|l| l.iter().map(|x| view! { <div>{x.clone()}</div> }).collect_view())}</div>
            </Show>
        </section>
        <section class="group" data-feature="intune">
            <h3>"Intune"</h3>
            {move || info.get().map(|i| match i.intunewin.clone() {
                None => view! { <p class="note">"Build the package to create the .intunewin file."</p> }.into_any(),
                Some(f) => view! {
                    <dl class="kv"><dt>"Package"</dt><dd class="mono">{f.clone()}</dd></dl>
                    <p class="note">"Upload it in the Intune admin center as a Windows app (Win32); README-DEPLOY.md lists the commands and the detection script. Uploading from adtwrap comes later."</p>
                    <div class="row-actions"><button class="btn" type="button" on:click=show(Some(f))>"Show in Explorer"</button></div>
                }.into_any(),
            })}
        </section>
        <section class="group" data-feature="workspaceone">
            <h3>"Workspace ONE"</h3>
            {move || info.get().map(|i| match i.workspaceone.clone() {
                None => view! { <p class="note">"Build the package to create the zip and the detection script in Release\\WorkspaceONE."</p> }.into_any(),
                Some(w) => view! {
                    <dl class="kv">
                        <dt>"Package"</dt><dd class="mono">{w.zip.clone()}</dd>
                        <dt>"Detection"</dt><dd class="mono">{w.detect_script.clone()}</dd>
                    </dl>
                    <p class="note">"Upload both in the UEM console as a Windows app; the Workspace ONE section of README-DEPLOY.md lists the commands and settings to enter."</p>
                    <div class="row-actions"><button class="btn" type="button" on:click=show(Some(w.zip))>"Show in Explorer"</button></div>
                }.into_any(),
            })}
        </section>
    }
}
