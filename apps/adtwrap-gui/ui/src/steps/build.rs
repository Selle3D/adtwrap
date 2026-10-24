//! 8 Build & Test: build `Release`, then run it in Windows Sandbox or on this machine.

use adtwrap_types::Severity;
use adtwrap_types::footprint::{Footprint, Verdict};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::head;
use crate::api;
use crate::dto::{Cleanup, TestRun};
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
    let info = c.test_info;
    let place = RwSignal::new("sandbox".to_string());
    let sequence = RwSignal::new("Install,Uninstall".to_string());
    let mode = RwSignal::new("Silent".to_string());
    let network = RwSignal::new(false);
    let keep_open = RwSignal::new(false);
    let previous = RwSignal::new(String::new());
    let footprint = RwSignal::new(true);
    let checks = RwSignal::new(Vec::<&'static str>::new());
    // The new-logon check is only offered, and only sent, while there is a per-user part.
    let per_user = move || {
        c.project
            .with(|p| p.as_ref().is_some_and(|p| p.per_user.is_active()))
    };
    let wanted_checks = move || {
        let per_user = untrack(per_user);
        checks.with_untracked(|list| {
            list.iter()
                .copied()
                .filter(|v| per_user || *v != PER_USER_CHECK)
                .collect::<Vec<_>>()
        })
    };
    let running = c.test_running;
    let opened = RwSignal::new(None::<usize>);
    // "sequence": a fresh sandbox per run; "session": one sandbox, step by step.
    let how = RwSignal::new("sequence".to_string());
    let session = c.session;
    // The runs and the session live in Ctx, so a run that ends after this view is gone
    // still lands; the view only follows them.
    Effect::new(move || {
        if info.with(|i| i.as_ref().is_some_and(|i| !i.sandbox))
            && place.try_get_untracked().as_deref() == Some("sandbox")
        {
            place.set("local".into());
        }
    });
    Effect::new(move || {
        if session.with(Option::is_some) {
            how.set("session".into());
        }
    });
    let load = move || c.load_tests();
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
        let opts = json!({ "place": place.get_untracked(), "steps": steps, "networking": network.get_untracked(), "keep_open": keep_open.get_untracked(), "previous": earlier, "footprint": footprint.get_untracked(), "checks": wanted_checks() });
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
    // "Ignore this": the line's pattern goes into the package's [test] ignore, and the
    // recorded runs are judged again with it.
    let ignore_line = move |pattern: String| {
        c.edit(|p| {
            if !p.test.ignore.contains(&pattern) {
                p.test.ignore.push(pattern);
            }
        });
        let Some(dir) = c.project_dir() else { return };
        spawn_local(async move {
            c.save_now().await;
            match api::call::<Vec<TestRun>>("rejudge_tests", json!({ "project_dir": dir })).await {
                Ok(runs) => info.update(|i| {
                    if let Some(i) = i {
                        i.runs = runs;
                    }
                }),
                Err(e) => c.say(e),
            }
        });
    };
    let ignore_company = move |pattern: String| {
        let Some(dir) = c.project_dir() else { return };
        spawn_local(async move {
            match api::call::<Vec<TestRun>>(
                "ignore_for_company",
                json!({ "project_dir": dir, "pattern": pattern }),
            )
            .await
            {
                Ok(runs) => {
                    c.say("Added to the company's ignore list");
                    info.update(|i| {
                        if let Some(i) = i {
                            i.runs = runs;
                        }
                    });
                }
                Err(e) => c.say(e),
            }
        });
    };
    let runs = move || {
        info.with(|i| {
            let list = i.as_ref().map(|i| i.runs.clone()).unwrap_or_default();
            if list.is_empty() {
                return view! { <p class="note">"No test runs recorded yet."</p> }.into_any();
            }
            let read_only = c.read_only();
            let rows = list
                .into_iter()
                .enumerate()
                .rev()
                .map(|(n, t)| {
                    let good = matches!(t.exit_code, 0 | 1641 | 3010);
                    let time = t.seconds.map(|s| format!("{s:.0} s")).unwrap_or_default();
                    let fp = t.footprint.clone();
                    let open = move || opened.get() == Some(n);
                    let cell = match &fp {
                        None => view! { <span class="hint">"—"</span> }.into_any(),
                        Some(f) => {
                            let (class, text) = match f.verdict {
                                Verdict::Clean => ("badge ok", "Clean ✓".to_string()),
                                Verdict::LeftBehind => {
                                    ("badge warn", format!("Left behind ✗ {}", f.total))
                                }
                                Verdict::Changes => ("badge", format!("{} changes", f.total)),
                            };
                            view! {
                                <button type="button" class="linkish" aria-expanded=move || open().to_string()
                                    on:click=move |_| opened.update(|o| *o = if *o == Some(n) { None } else { Some(n) })>
                                    <span class=class>{text}</span>" "{move || if open() { "▾" } else { "▸" }}</button>
                            }
                            .into_any()
                        }
                    };
                    let toggle = move |_| opened.update(|o| *o = if *o == Some(n) { None } else { Some(n) });
                    let check_cell = match &t.check {
                        None => view! { <span class="hint">"—"</span> }.into_any(),
                        Some(ch) => view! {
                            <button type="button" class="linkish" title=ch.detail.clone() on:click=toggle>
                                <span class=if ch.passed { "badge ok" } else { "badge warn" }>
                                    {format!("{} {}", if ch.passed { "✓" } else { "✗" }, ch.name)}</span></button>
                        }
                        .into_any(),
                    };
                    let has_detail = fp.is_some() || t.check.is_some() || t.screenshot.is_some();
                    let check = t.check.clone();
                    let shot = t.screenshot.clone();
                    let detail = has_detail.then(|| {
                        view! { <Show when=open>
                            <tr class="fp-detail"><td colspan="9">
                                {check.clone().map(|ch| view! {
                                    <p class=if ch.passed { "note" } else { "warn-text" }>
                                        <strong>{ch.name.clone()}</strong>": "{ch.detail.clone()}</p>
                                })}
                                {shot.clone().map(screenshot_view)}
                                {fp.clone().map(|f| footprint_detail(f, ignore_line, ignore_company, read_only))}
                            </td></tr>
                        </Show> }
                    });
                    view! {
                        <tr>
                            <td>{t.when}</td><td>{t.place}</td><td>{t.kind}</td><td>{t.mode}</td>
                            <td><span class=if good { "badge ok" } else { "badge warn" }>{t.exit_code}</span></td>
                            <td>{t.detection}</td><td>{time}</td><td>{cell}</td><td>{check_cell}</td>
                        </tr>
                        {detail}
                    }
                })
                .collect_view();
            view! {
                <div class="tablewrap"><table class="list">
                    <thead><tr><th>"When"</th><th>"Where"</th><th>"Type"</th><th>"Mode"</th><th>"Exit code"</th><th>"Detection"</th><th>"Time"</th><th>"Footprint"</th><th>"Check"</th></tr></thead>
                    <tbody>{rows}</tbody>
                </table></div>
            }
            .into_any()
        })
    };
    let ignored = move || {
        c.project.with(|p| {
            p.as_ref()
                .map(|p| p.test.ignore.clone())
                .unwrap_or_default()
        })
    };
    let session_mode = move || place.get() == "sandbox" && how.get() == "session";
    let busy = c.session_busy;
    let session_call = move |command: &'static str, args: serde_json::Value| {
        busy.set(true);
        c.test_log.set(Vec::new());
        spawn_local(async move {
            match api::call::<serde_json::Value>(command, args).await {
                Ok(_) => {}
                Err(e) => c.say(e),
            }
            busy.set(false);
            load();
        });
    };
    let start_session = move |_| {
        let Some(dir) = c.project_dir() else { return };
        let earlier = previous.get_untracked();
        let earlier = if earlier.is_empty() {
            serde_json::Value::Null
        } else {
            earlier.into()
        };
        let opts = json!({ "networking": network.get_untracked(), "previous": earlier, "footprint": footprint.get_untracked() });
        session_call("session_start", json!({ "project_dir": dir, "opts": opts }));
    };
    let step = move |which: &'static str| {
        session_call(
            "session_step",
            json!({ "step": which, "mode": mode.get_untracked() }),
        );
    };
    let ours = move || {
        let dir = c.project_dir().unwrap_or_default().to_lowercase();
        session.with(|s| {
            s.as_ref()
                .is_some_and(|s| s.project_dir.to_lowercase() == dir)
        })
    };
    let session_card = move || {
        let Some(s) = session.get() else {
            return view! {
                <p class="note" style="margin:10px 0 0">"A session opens one Windows Sandbox and keeps it open: run Install, try the app in the sandbox window, then Uninstall, all in the same sandbox. Each step is recorded like a test run."</p>
                <div class="row-actions">
                    <button class="btn primary" type="button" prop:disabled=move || busy.get() || c.read_only() || !sandbox() on:click=start_session>
                        {move || if busy.get() { "Starting…" } else { "Start session" }}</button>
                    <span class="hint">"The first start takes a minute or two."</span>
                </div>
            }
            .into_any();
        };
        if !s.alive {
            return view! {
                <p class="warn-text" style="margin:10px 0 0">{format!("The sandbox of the session for {} is no longer running.", s.package)}</p>
                <div class="row-actions">
                    <button class="btn" type="button" prop:disabled=move || busy.get() on:click=move |_| session_call("session_end", json!({}))>"End session"</button>
                </div>
            }
            .into_any();
        }
        if !ours() {
            return view! {
                <p class="note" style="margin:10px 0 0">{format!("A session for {} is running. Open that package to continue it, or end it.", s.package)}</p>
                <div class="row-actions">
                    <button class="btn" type="button" prop:disabled=move || busy.get() on:click=move |_| session_call("session_end", json!({}))>"End session"</button>
                </div>
            }
            .into_any();
        }
        let earlier = s.previous.clone();
        let has_earlier = earlier.is_some();
        let stop = move || busy.get() || c.read_only();
        view! {
            <div class="session">
                <p class="note" style="margin:10px 0 6px">
                    <span class="badge ok">"Sandbox running"</span>" "
                    {format!("Session for {} since {} · {} step(s)", s.package, s.when, s.sandbox.steps)}
                </p>
                <div class="row-actions" style="flex-wrap:wrap">
                    <Show when=move || has_earlier>
                        <button class="btn" type="button" prop:disabled=stop on:click=move |_| step("install_previous")>
                            {format!("Install {}", earlier.clone().unwrap_or_default())}</button>
                    </Show>
                    <button class="btn primary" type="button" prop:disabled=stop on:click=move |_| step("install")>"Install"</button>
                    <button class="btn" type="button" prop:disabled=stop on:click=move |_| step("uninstall")>"Uninstall"</button>
                    <button class="btn" type="button" prop:disabled=stop on:click=move |_| step("repair")>"Repair"</button>
                    <button class="btn" type="button" prop:disabled=stop on:click=move |_| step("detect")>"Check detection"</button>
                    <button class="btn" type="button" prop:disabled=stop on:click=move |_| step("launch")
                        title="Starts the app's main program on the sandbox desktop, checks it keeps running and takes a screenshot">"Start the app"</button>
                    <button class="btn" type="button" prop:disabled=stop on:click=move |_| step("changes")
                        title="Records what differs from the start now, e.g. after trying the app">"Show changes since start"</button>
                </div>
                <div class="row-actions" style="flex-wrap:wrap">
                    <button class="btn" type="button" prop:disabled=stop on:click=move |_| session_call("session_update", json!({}))
                        title="After a new build: the sandbox gets it for the next step">"Update package"</button>
                    <button class="btn" type="button" prop:disabled=move || busy.get() on:click=move |_| session_call("session_connect", json!({}))>"Show sandbox window"</button>
                    <button class="btn" type="button" prop:disabled=move || busy.get() on:click=move |_| session_call("session_end", json!({}))>"End session"</button>
                    <span class="hint">{move || if busy.get() { "Working in the sandbox…" } else { "Ending the session closes the sandbox." }}</span>
                </div>
            </div>
        }
        .into_any()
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
            <Show when=move || place.get() == "sandbox">
                <div class="field" style="max-width:420px;margin-bottom:10px"><label>"How"</label>
                    <select aria-label="How" on:change=move |ev| how.set(event_target_value(&ev))>
                        <option value="sequence" selected=move || how.get() == "sequence">"Run the steps in a fresh sandbox"</option>
                        <option value="session" selected=move || how.get() == "session">"Step by step in one sandbox (session)"</option>
                    </select></div>
            </Show>
            <div class="grid">
                <div class="field"><label>"Where"</label>
                    <select aria-label="Where" on:change=move |ev| place.set(event_target_value(&ev))>
                        <option value="sandbox" selected=move || place.get() == "sandbox" disabled=move || !sandbox()>
                            {move || if sandbox() { "Windows Sandbox" } else { "Windows Sandbox (not installed)" }}</option>
                        <option value="local" selected=move || place.get() == "local">"This machine"</option>
                    </select></div>
                <Show when=move || !session_mode()>
                    <div class="field"><label>"Steps"</label>
                        <select aria-label="Steps" on:change=move |ev| sequence.set(event_target_value(&ev))>
                            {SEQUENCES.iter().map(|(v, l)| view! { <option value=*v selected=move || sequence.get() == *v>{*l}</option> }).collect_view()}
                        </select></div>
                </Show>
                <div class="field"><label>"Deploy mode"</label>
                    <select aria-label="Deploy mode" on:change=move |ev| mode.set(event_target_value(&ev))>
                        {["Silent", "Interactive", "NonInteractive"].into_iter().map(|m| view! { <option value=m selected=move || mode.get() == m>{m}</option> }).collect_view()}
                    </select></div>
            </div>
            <Show when=move || place.get() == "sandbox">
                <label class="toggle" style="margin-top:10px"><input type="checkbox" prop:checked=network on:change=move |ev| network.set(event_target_checked(&ev)) />
                    <span>"Network access"<small>"Off by default, so the package proves it needs nothing from the network."</small></span></label>
                <Show when=move || !session_mode()>
                    <label class="toggle" style="margin-top:6px"><input type="checkbox" prop:checked=keep_open on:change=move |ev| keep_open.set(event_target_checked(&ev)) />
                        <span>"Keep the sandbox open"<small>"Look around after the run. Windows runs one sandbox at a time, so close it before the next test."</small></span></label>
                </Show>
                <label class="toggle" style="margin-top:6px"><input type="checkbox" prop:checked=footprint on:change=move |ev| footprint.set(event_target_checked(&ev)) />
                    <span>"Check for leftovers"<small>"Records what every step changes (about 15 seconds per step). An uninstall that leaves files, registry entries, services or tasks behind fails."</small></span></label>
                <Show when=move || !session_mode()>
                    <div class="field" style="margin-top:10px">
                        <label>"Also check"</label>
                        <div class="checks">{CHECKS.iter().map(|(v, l, help)| view! {
                            <label class="toggle" hidden=move || *v == PER_USER_CHECK && !per_user()><input type="checkbox"
                                prop:checked=move || checks.with(|c| c.contains(v))
                                on:change=move |ev| {
                                    let on = event_target_checked(&ev);
                                    checks.update(|c| { c.retain(|x| x != v); if on { c.push(v); } });
                                } />
                                <span>{*l}<small>{*help}</small></span></label>
                        }).collect_view()}</div>
                    </div>
                </Show>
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
            <Show when=move || !session_mode() fallback=session_card>
                <div class="row-actions">
                    <button class="btn primary" type="button" prop:disabled=move || running.get() || c.read_only() on:click=run>
                        {move || if running.get() { "Running…" } else { "Run test" }}</button>
                    <span class="hint">"Results go into PACKAGING-REPORT.md."</span>
                </div>
            </Show>
            <Show when=move || !c.test_log.with(Vec::is_empty)>
                <div class="log" style="margin-top:12px">{log}</div>
            </Show>
            <div style="margin-top:12px">{runs}</div>
            {cleanup_section()}
            <Show when=move || !ignored().is_empty()>
                <div class="field" style="margin-top:12px">
                    <label>"Ignored by this package"</label>
                    <span class="inherit">"Footprint entries that may stay or are not the package's doing. The company's own list is .adtwrap\\footprint-ignore.txt."</span>
                    <ul class="fp-ignored">{move || ignored().into_iter().enumerate().map(|(i, p)| view! {
                        <li><code>{p}</code>
                            <button type="button" class="btn small" prop:disabled=move || c.read_only()
                                on:click=move |_| c.edit(|p| { if i < p.test.ignore.len() { p.test.ignore.remove(i); } })>"Remove"</button></li>
                    }).collect_view()}</ul>
                </div>
            </Show>
        </section>
    }
}

/// Steps for the uninstall from what the last sandbox uninstall left behind, for the
/// package's own folders, keys, services and tasks; the rest is listed to judge by hand.
fn cleanup_section() -> impl IntoView {
    let c = ctx();
    let found = RwSignal::new(None::<Cleanup>);
    // Asked again whenever the recorded runs change (a run ended, "Ignore this").
    Effect::new(move || {
        c.test_info.track();
        let Some(dir) = c.project_dir() else { return };
        spawn_local(async move {
            if let Ok(x) =
                api::call::<Cleanup>("cleanup_suggestions", json!({ "project_dir": dir })).await
            {
                found.set(Some(x));
            }
        });
    });
    let same = |a: &adtwrap_types::Action, b: &adtwrap_types::Action| {
        a.command == b.command && a.params == b.params && a.script == b.script
    };
    let in_use = move |a: &adtwrap_types::Action| {
        c.project.with(|p| {
            p.as_ref()
                .is_some_and(|p| p.uninstall.iter().any(|u| same(u, a)))
        })
    };
    move || {
        found
            .get()
            .filter(|f| !f.suggestions.is_empty() || !f.notes.is_empty())
            .map(|f| {
                let all: Vec<adtwrap_types::Action> =
                    f.suggestions.iter().map(|s| s.action.clone()).collect();
                let add_all = move |_| {
                    let all = all.clone();
                    c.edit(move |p| {
                        for a in all {
                            if !p.uninstall.iter().any(|u| same(u, &a)) {
                                p.uninstall.push(a);
                            }
                        }
                    });
                    c.say("Added to the uninstall (Post-Uninstall); build and test again");
                };
                let rows = f
                    .suggestions
                    .into_iter()
                    .map(|s| {
                        let (a1, a2, a3) = (s.action.clone(), s.action.clone(), s.action);
                        view! {
                            <li>
                                <div style="display:flex;gap:10px;align-items:center">
                                    <span style="flex:1">{s.title}</span>
                                    <button type="button" class="btn small"
                                        prop:disabled=move || c.read_only() || in_use(&a1)
                                        on:click=move |_| { let a = a3.clone(); c.edit(|p| p.uninstall.push(a)); }>
                                        {move || if in_use(&a2) { "In the uninstall" } else { "Add to uninstall" }}</button>
                                </div>
                                <pre class="mono" style="margin:4px 0 0;white-space:pre-wrap">{s.code}</pre>
                            </li>
                        }
                    })
                    .collect_view();
                let notes = f
                    .notes
                    .into_iter()
                    .map(|n| view! { <li>{n}</li> })
                    .collect_view();
                let has_rows = !rows.is_empty();
                view! {
                    <section class="group" style="margin-top:16px">
                        <h3>"Clean up what the uninstall left"</h3>
                        <p class="note">{format!("From the uninstall tested {}. Steps go into Post-Uninstall; only the package's own folders, keys, services and tasks are suggested.", f.when)}</p>
                        {has_rows.then(|| view! {
                            <div class="row-actions" style="margin:6px 0 10px">
                                <button type="button" class="btn primary small" prop:disabled=move || c.read_only() on:click=add_all>"Add all to the uninstall"</button>
                            </div>
                        })}
                        <ul class="fp-ignored">{rows}</ul>
                        <details style="margin-top:8px">
                            <summary>"Left to you"</summary>
                            <ul class="hint">{notes}</ul>
                        </details>
                    </section>
                }
            })
    }
}

/// The scenarios a sandbox run can check as well: value, label, help.
const CHECKS: &[(&str, &str, &str)] = &[
    (
        "uninstall_missing",
        "Uninstall when nothing is installed",
        "Runs first; must end with 0 or 1605, without errors or hanging.",
    ),
    (
        "reinstall",
        "Install twice",
        "Installs again over the installed copy; must succeed and remove nothing.",
    ),
    (
        "repair",
        "Repair",
        "Removes the app's main program, runs Repair and expects it back.",
    ),
    (
        "launch",
        "Start the app",
        "Starts the main program on the sandbox desktop, expects it to keep running, takes a screenshot.",
    ),
    (
        "close_running",
        "Install while the app runs",
        "Starts the app, installs again and expects the install to close it (Behaviour → processes to close).",
    ),
    (
        PER_USER_CHECK,
        "A new logon gets the per-user part",
        "Runs the Active Setup entry again as the signed-in user, as at the next logon; it must succeed and leave its receipt (Per user).",
    ),
];

/// The check only a package with a per-user part offers.
const PER_USER_CHECK: &str = "new_logon";

/// A screenshot from a test run, read from the package's Documentation folder.
fn screenshot_view(rel: String) -> impl IntoView {
    let c = ctx();
    let src = RwSignal::new(None::<String>);
    if let Some(dir) = c.project_dir() {
        let docs = dir
            .rsplit_once('\\')
            .map(|(parent, _)| format!("{parent}\\Documentation"))
            .unwrap_or_default();
        let path = format!("{docs}\\{}", rel.replace('/', "\\"));
        spawn_local(async move {
            if let Ok(v) = api::call::<serde_json::Value>("read_doc", json!({ "path": path })).await
            {
                src.set(v.get("image").and_then(|i| i.as_str()).map(str::to_string));
            }
        });
    }
    view! {
        <figure class="shot">
            {move || src.get().map(|s| view! { <img src=s alt="The sandbox desktop after starting the app" /> })}
            <figcaption class="hint">{format!("Documentation\\{}", rel.replace('/', "\\"))}</figcaption>
        </figure>
    }
}

/// What a step changed, per category, with "Ignore this" on every line.
fn footprint_detail(
    f: Footprint,
    ignore_line: impl Fn(String) + Copy + Send + Sync + 'static,
    ignore_company: impl Fn(String) + Copy + Send + Sync + 'static,
    read_only: bool,
) -> impl IntoView {
    let lede = match f.verdict {
        Verdict::Clean => {
            "Nothing is left of the package: the machine is as it was before the first step."
        }
        Verdict::LeftBehind => {
            "Still there after the uninstall, compared with before the first step. Ignore what may stay (user settings, shared runtimes) and the uninstall counts as clean."
        }
        Verdict::Changes => {
            "What this step changed. A folder or key stands for everything new beneath it."
        }
    };
    let mut parts: Vec<String> = f
        .counts
        .iter()
        .map(|(c, n)| format!("{n} {}", c.label().to_lowercase()))
        .collect();
    if f.ignored > 0 {
        parts.push(format!(
            "{} entries of Windows or the ignore lists left out",
            f.ignored
        ));
    }
    let counts = parts.join(" · ");
    let more = (f.more > 0).then(|| {
        view! { <li class="hint">{format!("… and {} more in {}", f.more, f.file)}</li> }
    });
    let lines = f
        .lines
        .into_iter()
        .map(|l| {
            let pattern = l.ignore_pattern();
            let for_company = pattern.clone();
            let title = pattern.clone();
            let inside = (l.children > 0).then(|| format!(" and {} inside", l.children));
            view! {
                <li>
                    <span class="fp-sign">{l.change.sign()}</span>
                    <span class="badge">{l.category.label()}</span>
                    <code>{l.item}</code><span class="hint">{inside}</span>
<span class="fp-actions">
                    <button type="button" class="btn small" title=title prop:disabled=read_only
                        on:click=move |_| ignore_line(pattern.clone())>"Ignore this"</button>
                    <button type="button" class="btn small" title="Add to the company's .adtwrap\\footprint-ignore.txt: for what Windows itself changes" prop:disabled=read_only
                        on:click=move |_| ignore_company(for_company.clone())>"For every package"</button></span>
                </li>
            }
        })
        .collect_view();
    view! {
        <div class="fp">
            <p class="note">{lede}</p>
            <p class="hint">{counts}</p>
            <ul class="fp-lines">{lines}{more}</ul>
        </div>
    }
}
