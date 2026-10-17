//! 8 Build & Test: build `Release`, then run it in Windows Sandbox or on this machine.

use adtwrap_types::Severity;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::head;
use crate::api;
use crate::dto::{TestInfo, TestRun};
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
        {test_section()}
    }
}

const SEQUENCES: &[(&str, &str)] = &[
    ("Install,Uninstall", "Install, then uninstall"),
    ("Install", "Install"),
    ("Uninstall", "Uninstall"),
    ("Repair", "Repair"),
];

/// Run the built package in Windows Sandbox or on this machine, with the toolkit's log
/// followed live; every run is recorded in the packaging report.
fn test_section() -> impl IntoView {
    let c = ctx();
    let info = RwSignal::new(None::<TestInfo>);
    let place = RwSignal::new("sandbox".to_string());
    let sequence = RwSignal::new("Install,Uninstall".to_string());
    let mode = RwSignal::new("Silent".to_string());
    let network = RwSignal::new(false);
    let keep_open = RwSignal::new(false);
    let previous = RwSignal::new(String::new());
    let running = RwSignal::new(false);
    let load = move || {
        let Some(dir) = c.project_dir() else { return };
        spawn_local(async move {
            if let Ok(i) = api::call::<TestInfo>("test_info", json!({ "project_dir": dir })).await {
                if !i.sandbox && place.get_untracked() == "sandbox" {
                    place.set("local".into());
                }
                info.set(Some(i));
            }
        });
    };
    load();
    let sandbox = move || info.with(|i| i.as_ref().is_some_and(|i| i.sandbox));
    let run = move |_| {
        let Some(dir) = c.project_dir() else { return };
        let steps: Vec<_> = sequence
            .get_untracked()
            .split(',')
            .map(|k| json!({ "kind": k, "mode": mode.get_untracked() }))
            .collect();
        let earlier = previous.get_untracked();
        let earlier = if earlier.is_empty() {
            serde_json::Value::Null
        } else {
            earlier.into()
        };
        let opts = json!({ "place": place.get_untracked(), "steps": steps, "networking": network.get_untracked(), "keep_open": keep_open.get_untracked(), "previous": earlier });
        running.set(true);
        c.test_log.set(Vec::new());
        spawn_local(async move {
            match api::call::<Vec<TestRun>>("run_test", json!({ "project_dir": dir, "opts": opts }))
                .await
            {
                Ok(r) => {
                    let ok = r
                        .iter()
                        .all(|t| t.exit_code == 0 || t.exit_code == 3010 || t.exit_code == 1641);
                    c.say(if ok {
                        "Test run finished"
                    } else {
                        "Test run finished with errors"
                    });
                }
                Err(e) => c.say(e),
            }
            running.set(false);
            load();
        });
    };
    let runs = move || {
        info.with(|i| {
            let list = i.as_ref().map(|i| i.runs.clone()).unwrap_or_default();
            if list.is_empty() {
                return view! { <p class="note">"No test runs recorded yet."</p> }.into_any();
            }
            view! {
                <div class="tablewrap"><table class="list">
                    <thead><tr><th>"When"</th><th>"Where"</th><th>"Type"</th><th>"Mode"</th><th>"Exit code"</th><th>"Detection"</th></tr></thead>
                    <tbody>{list.into_iter().rev().map(|t| {
                        let good = matches!(t.exit_code, 0 | 1641 | 3010);
                        view! { <tr>
                            <td>{t.when}</td><td>{t.place}</td><td>{t.kind}</td><td>{t.mode}</td>
                            <td><span class=if good { "badge ok" } else { "badge warn" }>{t.exit_code}</span></td>
                            <td>{t.detection}</td>
                        </tr> }
                    }).collect_view()}</tbody>
                </table></div>
            }
            .into_any()
        })
    };
    let log = move || {
        c.test_log.with(|l| {
            l.iter()
                .map(|line| view! { <div>{line.clone()}</div> })
                .collect_view()
        })
    };
    view! {
        <section class="group">
            <h3>"Test"</h3>
            <div class="grid">
                <div class="field"><label>"Where"</label>
                    <select aria-label="Where" on:change=move |ev| place.set(event_target_value(&ev))>
                        <option value="sandbox" selected=move || place.get() == "sandbox" disabled=move || !sandbox()>
                            {move || if sandbox() { "Windows Sandbox" } else { "Windows Sandbox (not installed)" }}</option>
                        <option value="local" selected=move || place.get() == "local">"This machine"</option>
                    </select></div>
                <div class="field"><label>"Steps"</label>
                    <select aria-label="Steps" on:change=move |ev| sequence.set(event_target_value(&ev))>
                        {SEQUENCES.iter().map(|(v, l)| view! { <option value=*v selected=move || sequence.get() == *v>{*l}</option> }).collect_view()}
                    </select></div>
                <div class="field"><label>"Deploy mode"</label>
                    <select aria-label="Deploy mode" on:change=move |ev| mode.set(event_target_value(&ev))>
                        {["Silent", "Interactive", "NonInteractive"].into_iter().map(|m| view! { <option value=m selected=move || mode.get() == m>{m}</option> }).collect_view()}
                    </select></div>
            </div>
            <Show when=move || place.get() == "sandbox">
                <label class="toggle" style="margin-top:10px"><input type="checkbox" prop:checked=network on:change=move |ev| network.set(event_target_checked(&ev)) />
                    <span>"Network access"<small>"Off by default, so the package proves it needs nothing from the network."</small></span></label>
                <label class="toggle" style="margin-top:6px"><input type="checkbox" prop:checked=keep_open on:change=move |ev| keep_open.set(event_target_checked(&ev)) />
                    <span>"Keep the sandbox open"<small>"Look around after the run. Windows runs one sandbox at a time, so close it before the next test."</small></span></label>
                <div class="field" style="margin-top:10px;max-width:420px">
                    <label>"Install an earlier version first"</label>
                    <select aria-label="Install an earlier version first" on:change=move |ev| previous.set(event_target_value(&ev))>
                        <option value="" selected=move || previous.get().is_empty()>"No, start from a clean sandbox"</option>
                        {move || info.with(|i| i.as_ref().map(|i| i.built_versions.clone()).unwrap_or_default()).into_iter().map(|v| {
                            let (v1, v2) = (v.clone(), v.clone());
                            view! { <option value=v1 selected=move || previous.get() == v2>{v}</option> }
                        }).collect_view()}
                    </select>
                    <span class="inherit">"Shows whether this version replaces the earlier one: after each step the report says whether it is still installed. Only built versions are listed."</span>
                </div>
            </Show>
            <Show when=move || place.get() == "local">
                <p class="warn-text" style="margin:10px 0 0">"This installs on this computer, with administrator rights. Prefer Windows Sandbox or a test machine."</p>
            </Show>
            <div class="row-actions">
                <button class="btn primary" type="button" prop:disabled=move || running.get() || c.read_only() on:click=run>
                    {move || if running.get() { "Running…" } else { "Run test" }}</button>
                <span class="hint">"Results go into PACKAGING-REPORT.md."</span>
            </div>
            <Show when=move || !c.test_log.with(Vec::is_empty)>
                <div class="log" style="margin-top:12px">{log}</div>
            </Show>
            <div style="margin-top:12px">{runs}</div>
        </section>
    }
}
