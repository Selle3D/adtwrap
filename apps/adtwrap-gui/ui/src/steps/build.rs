//! 8 Build & Test: build `Release\` and read the log. Test runs come with the runner.

use adtwrap_types::Severity;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::head;
use crate::api;
use crate::state::ctx;

pub fn view() -> impl IntoView {
    let c = ctx();
    c.span.set(None);
    let problems = move || {
        c.preview.with(|p| {
            p.iter()
                .flat_map(|p| p.diagnostics.iter().cloned())
                .collect::<Vec<_>>()
        })
    };
    let log = move || {
        c.build_log.with(|l| {
            l.iter()
                .map(|line| {
                    let class = if line.starts_with("wrote") || line.starts_with("copied") {
                        "ok"
                    } else {
                        ""
                    };
                    view! { <div class=class>{line.clone()}</div> }
                })
                .collect_view()
        })
    };
    let result = move || {
        c.build_result.get().map(|r| match r {
            Ok(b) => {
                let release = b.release.clone();
                view! {
                    <section class="group">
                        <h3>"Release"<span class="badge ok">"built"</span></h3>
                        <dl class="kv">
                            <dt>"Package"</dt><dd class="mono">{b.package_name.clone()}</dd>
                            <dt>"Folder"</dt><dd class="mono">{b.release.clone()}</dd>
                            <dt>"PSADT"</dt><dd>{format!("{} ({})", b.psadt_version, b.psadt_source)}</dd>
                            <dt>"Template"</dt><dd>{b.template.clone()}</dd>
                            <dt>"Warnings"</dt><dd>{b.warnings.len()}</dd>
                        </dl>
                        <div class="row-actions">
                            <button class="btn small" type="button" on:click=move |_| {
                                let p = release.clone();
                                spawn_local(async move { if let Err(e) = api::run("show_in_explorer", json!({ "path": p })).await { c.say(e) } });
                            }>"Show in Explorer"</button>
                        </div>
                    </section>
                }
                .into_any()
            }
            Err(e) => view! {
                <section class="group"><h3>"The build failed"</h3><p class="err-text">{e}</p></section>
            }
            .into_any(),
        })
    };
    view! {
        {head("Build & Test", "Building writes Release\\PSADT, the detection script and manifest, and the documents. The toolkit is taken from the cache, the local module or a verified download.")}
        <section class="group">
            <h3>"Build"</h3>
            <div class="grid">
                <div class="field wide">
                    <label>"Changelog line"</label>
                    <input type="text" aria-label="Changelog line" placeholder="What changed in this build"
                        prop:value=c.build_note on:input=move |ev| c.build_note.set(event_target_value(&ev)) />
                </div>
            </div>
            <div class="row-actions">
                <button class="btn primary" type="button" prop:disabled=move || c.building.get() || c.read_only()
                    on:click=move |_| c.build()>{move || if c.building.get() { "Building…" } else { "Build release" }}</button>
            </div>
            <Show when=move || !c.build_log.with(Vec::is_empty)>
                <div class="log" style="margin-top:12px">{log}</div>
            </Show>
        </section>
        {result}
        <section class="group">
            <h3>"Validation"</h3>
            {move || {
                let list = problems();
                if list.is_empty() {
                    view! { <p class="note">"No problems found."</p> }.into_any()
                } else {
                    view! {
                        <ul class="diag-list">
                            {list.into_iter().map(|d| {
                                let word = if d.severity == Severity::Error { "error" } else { "warning" };
                                view! { <li><span class="badge">{word}</span><span>{d.message}</span><span class="loc">{d.location}</span></li> }
                            }).collect_view()}
                        </ul>
                    }.into_any()
                }
            }}
        </section>
        <section class="group">
            <h3>"Test"</h3>
            <p class="note">"Test runs on this machine and in Windows Sandbox, with the live log, are not in this version yet. Until then, run Release\\PSADT\\Invoke-AppDeployToolkit.exe -DeploymentType Install -DeployMode Silent in a test machine."</p>
        </section>
    }
}
