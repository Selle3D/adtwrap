//! 10 Test: run the build in Windows Sandbox or on this machine, with the toolkit's log
//! followed live; every run is recorded in the packaging report.

use adtwrap_types::footprint::{Footprint, Verdict};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::head;
use crate::api;
use crate::dto::{Cleanup, TestRun};
use crate::state::{Ctx, TestChoices, ctx};
use crate::widgets::log_view;

pub fn view() -> impl IntoView {
    let c = ctx();
    c.span.set(None);
    view! {
        {head("Test", "Run the built package in Windows Sandbox or on this machine and follow the toolkit's log. Every run is recorded in PACKAGING-REPORT.md.")}
        <Show when=move || c.building.get()>
            <section class="group">
                <h3>"Building"</h3>
                <p class="note">"The test starts when the build is done."
                    {move || c.running_for(c.build_timer).map(|t| view! { " "<span class="hint elapsed">{format!("Building for {t}")}</span> })}</p>
                {log_view(c.build_log, super::build::build_line)}
            </section>
        </Show>
        {test_section()}
        {super::publish::next_line(crate::state::Step::Test)}
    }
}

/// adtwrap's own lines stand back from the toolkit's in a test log; a failure stands out.
fn test_line(line: &str) -> &'static str {
    if line.starts_with("adtwrap: failed") {
        "warn"
    } else if line.starts_with("adtwrap:") {
        "dim"
    } else {
        ""
    }
}

/// What the test choices ask of `run_test`, for the package open.
pub fn test_options(c: Ctx) -> serde_json::Value {
    let TestChoices {
        place,
        sequence,
        mode,
        network,
        footprint,
        checks,
        keep_open,
        previous,
        prerequisites_first,
    } = c.test_choices;
    // The new-logon check is only sent while there is a per-user part.
    let per_user = c
        .project
        .with_untracked(|p| p.as_ref().is_some_and(|p| p.per_user.is_active()));
    let checks = checks.with_untracked(|list| {
        list.iter()
            .filter(|v| per_user || *v != PER_USER_CHECK)
            .cloned()
            .collect::<Vec<_>>()
    });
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
    json!({ "place": place.get_untracked(), "steps": steps, "networking": network.get_untracked(), "keep_open": keep_open.get_untracked(), "previous": earlier, "footprint": footprint.get_untracked(), "checks": checks, "prerequisites_first": prerequisites_first.get_untracked() })
}

pub(crate) const SEQUENCES: &[(&str, &str)] = &[
    ("Install,Uninstall", "Install, then uninstall"),
    ("Install", "Install"),
    ("Uninstall", "Uninstall"),
    ("Repair", "Repair"),
];

/// The choices, the session, the runs and what they found.
fn test_section() -> impl IntoView {
    let c = ctx();
    let info = c.test_info;
    // The choices live in Ctx, so they are still there after a visit to another step.
    let TestChoices {
        place,
        sequence,
        mode,
        network,
        footprint,
        checks,
        keep_open,
        previous,
        prerequisites_first,
    } = c.test_choices;
    // The new-logon check is only offered while there is a per-user part.
    let has_prerequisites = move || {
        c.project
            .with(|p| p.as_ref().is_some_and(|p| !p.prerequisites.is_empty()))
    };
    let per_user = move || {
        c.project
            .with(|p| p.as_ref().is_some_and(|p| p.per_user.is_active()))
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
    let cannot_run = move || c.building.get() || running.get() || c.read_only();
    // Release has no build yet (known once it was read): a test has nothing to run.
    let unbuilt = move || {
        c.release
            .with(|r| r.as_ref().is_some_and(|r| r.built_at.is_none()))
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
        let question = format!(
            "{pattern}\n\nGoes into the company's .adtwrap\\footprint-ignore.txt: no test of any package of the company counts it any more. Meant for what Windows itself changes; for this package alone, use Ignore this. Settings › Company lists it to remove again."
        );
        c.confirm_final(
            "Ignore for every package",
            question,
            "Ignore for every package",
            move || ignore_for_company(c, dir.clone(), pattern.clone()),
        );
    };
    let runs = move || {
        info.with(|i| {
            let list = i.as_ref().map(|i| i.runs.clone()).unwrap_or_default();
            if list.is_empty() {
                return view! { <p class="note">"No test runs recorded yet."</p> }.into_any();
            }
            let read_only = c.read_only();
            let framework = c.project.with_untracked(|p| {
                p.as_ref()
                    .and_then(|p| p.source.as_ref())
                    .and_then(|s| s.framework.clone())
            });
            let open_logs = move |_| {
                let Some(dir) = c.project_dir() else { return };
                spawn_local(async move {
                    if let Err(e) = api::run(
                        "open_package_folder",
                        json!({ "project_dir": dir, "folder": "test-logs" }),
                    )
                    .await
                    {
                        c.say(e);
                    }
                });
            };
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
                    let meaning = (!good)
                        .then(|| adtwrap_types::exit_codes::explain(t.exit_code, framework.as_deref()))
                        .flatten();
                    let has_detail = fp.is_some()
                        || t.check.is_some()
                        || t.screenshot.is_some()
                        || meaning.is_some()
                        || t.logs.is_some();
                    let check = t.check.clone();
                    let shot = t.screenshot.clone();
                    let logs = t.logs.clone();
                    let code = t.exit_code;
                    let code_cell = match &meaning {
                        None => view! { <span class=if good { "badge ok" } else { "badge warn" }>{code}</span> }.into_any(),
                        Some(m) => view! {
                            <button type="button" class="linkish" title=m.clone() aria-expanded=move || open().to_string() on:click=toggle>
                                <span class="badge warn">{code}</span>" "{move || if open() { "▾" } else { "▸" }}</button>
                        }
                        .into_any(),
                    };
                    let detail = has_detail.then(|| {
                        view! { <Show when=open>
                            <tr class="fp-detail"><td colspan="9">
                                {meaning.clone().map(|m| view! {
                                    <p class="warn-text"><strong>{format!("Exit code {code}")}</strong>": "{m}</p>
                                })}
                                {logs.clone().map(|z| view! {
                                    <p class="note">"Logs of this run: "<span class="mono">{format!("Documentation\\{}", z.replace('/', "\\"))}</span>" "
                                        <button type="button" class="btn small" on:click=open_logs>"Open the logs folder"</button></p>
                                })}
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
                            <td>{t.when}</td><td class="opt">{t.place}</td><td>{t.kind}</td><td class="opt">{t.mode}</td>
                            <td>{code_cell}</td>
                            <td>{t.detection}</td><td class="opt">{time}</td><td>{cell}</td><td>{check_cell}</td>
                        </tr>
                        {detail}
                    }
                })
                .collect_view();
            view! {
                <div class="tablewrap runs-wrap"><table class="list runs">
                    <thead><tr><th>"When"</th><th class="opt">"Where"</th><th>"Type"</th><th class="opt">"Mode"</th><th>"Exit code"</th><th>"Detection"</th><th class="opt">"Time"</th><th>"Footprint"</th><th>"Check"</th></tr></thead>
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
    // `what` names a long call (the start, a step) for the activity list with the time it
    // took; the quick ones pass None.
    let session_call =
        move |command: &'static str, args: serde_json::Value, what: Option<String>| {
            busy.set(true);
            let timer = c.session_timer;
            // A long step starts a log of its own; a quick call (the sandbox window, the
            // end) leaves the last step's log as it is.
            if what.is_some() {
                c.test_log.set(Vec::new());
                c.test_error.set(None);
                timer.start();
            }
            let name = c.package_name();
            spawn_local(async move {
                let r = api::call::<serde_json::Value>(command, args).await;
                let took = what.as_ref().map(|_| timer.stop());
                match (r, what, took) {
                    (Ok(_), Some(what), Some(took)) => {
                        c.test_log
                            .update(|l| l.push(format!("adtwrap: finished in {took}")));
                        c.log(format!("{name}: {what} finished ({took})"));
                    }
                    (Ok(_), ..) => {}
                    (Err(e), Some(what), Some(took)) => {
                        c.note(format!("{name}: {what} failed after {took}: {e}"));
                        c.test_log.update(|l| {
                            l.push(format!("adtwrap: failed: {e}"));
                            l.push(format!("adtwrap: finished in {took}"));
                        });
                        c.test_error.set(Some(format!("{what} failed: {e}")));
                    }
                    (Err(e), ..) => c.fail(e),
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
        session_call(
            "session_start",
            json!({ "project_dir": dir, "opts": opts }),
            Some("The start of the sandbox session".into()),
        );
    };
    let step = move |which: &'static str| {
        let what = match which {
            "install_previous" => "Install of the earlier version",
            "install" => "Install",
            "uninstall" => "Uninstall",
            "repair" => "Repair",
            "detect" => "Detection check",
            "launch" => "Start of the app",
            "changes" => "Changes since the start",
            other => other,
        };
        session_call(
            "session_step",
            json!({ "step": which, "mode": mode.get_untracked(), "project_dir": c.project_dir().unwrap_or_default() }),
            Some(format!("{what} in the sandbox session")),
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
                <p class="note gap-above">"A session opens one Windows Sandbox and keeps it open: run Install, try the app in the sandbox window, then Uninstall, all in the same sandbox. Each step is recorded like a test run."</p>
                <div class="row-actions">
                    <button class="btn primary" type="button" prop:disabled=move || busy.get() || c.read_only() || !sandbox() on:click=start_session>
                        {move || if busy.get() { "Starting…" } else { "Start session" }}</button>
                    <span class="hint elapsed">{move || match c.running_for(c.session_timer) {
                        Some(t) => format!("Starting for {t}; the first start takes a minute or two."),
                        None => "The first start takes a minute or two.".into(),
                    }}</span>
                </div>
            }
            .into_any();
        };
        if !s.alive {
            return view! {
                <p class="warn-text gap-above">{format!("The sandbox of the session for {} is no longer running.", s.package)}</p>
                <div class="row-actions">
                    <button class="btn" type="button" prop:disabled=move || busy.get() on:click=move |_| session_call("session_end", json!({}), None)>"End session"</button>
                </div>
            }
            .into_any();
        }
        if !ours() {
            return view! {
                <p class="note gap-above">{format!("A session for {} is running. Open that package to continue it, or end it.", s.package)}</p>
                <div class="row-actions">
                    <button class="btn" type="button" prop:disabled=move || busy.get() on:click=move |_| session_call("session_end", json!({}), None)>"End session"</button>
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
                    <button class="btn" type="button" prop:disabled=stop on:click=move |_| session_call("session_update", json!({ "project_dir": c.project_dir().unwrap_or_default() }), Some("The package update in the sandbox session".into()))
                        title="After a new build: the sandbox gets it for the next step">"Update package"</button>
                    <button class="btn" type="button" prop:disabled=move || busy.get() on:click=move |_| session_call("session_connect", json!({}), None)>"Show sandbox window"</button>
                    <button class="btn" type="button" prop:disabled=move || busy.get() on:click=move |_| session_call("session_end", json!({}), None)>"End session"</button>
                    <span class="hint elapsed">{move || match (busy.get(), c.running_for(c.session_timer)) {
                        (true, Some(t)) => format!("Working in the sandbox… {t}"),
                        (true, None) => "Working in the sandbox…".into(),
                        (false, _) => "Ending the session closes the sandbox.".into(),
                    }}</span>
                </div>
            </div>
        }
        .into_any()
    };
    // A run in Windows Sandbox can be stopped; one on this machine is never broken off.
    let cancelling = RwSignal::new(false);
    Effect::new(move || {
        if !running.get() {
            cancelling.set(false);
        }
    });
    let cancel = move |_| {
        cancelling.set(true);
        spawn_local(async move {
            let _ = api::run("cancel_run", json!({ "what": "test" })).await;
        });
    };
    view! {
        <section class="group">
            <h3>"Run"</h3>
            <Show when=move || place.get() == "sandbox">
                <div class="field narrow" style="margin-bottom:10px"><label>"How"</label>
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
                <Show when=move || !session_mode()>
                    <label class="toggle mt-10"><input type="checkbox" prop:checked=keep_open on:change=move |ev| keep_open.set(event_target_checked(&ev)) />
                        <span>"Keep the sandbox open"<small>"Look around after the run. Windows runs one sandbox at a time, so close it before the next test."</small></span></label>
                </Show>
                <label class="toggle" style="margin-top:6px"><input type="checkbox" prop:checked=footprint on:change=move |ev| footprint.set(event_target_checked(&ev)) />
                    <span>"Check for leftovers"<small>"Records what every step changes (about 15 seconds per step). An uninstall that leaves files, registry entries, services or tasks behind fails."</small></span></label>
                <Show when=move || !session_mode() && has_prerequisites()>
                    <label class="toggle" style="margin-top:6px"><input type="checkbox" prop:checked=prerequisites_first on:change=move |ev| prerequisites_first.set(event_target_checked(&ev)) />
                        <span>"Install the prerequisites first"<small>"Before the first step, so an uninstall is judged without them: the package keeps them on purpose. Off, the run shows the package install them itself, and an uninstall counts them as left behind."</small></span></label>
                </Show>
                <Show when=move || !session_mode()>
                    <div class="field mt-10">
                        <label>"Also check"</label>
                        <div class="checks">{CHECKS.iter().map(|(v, l, help)| view! {
                            <label class="toggle" hidden=move || *v == PER_USER_CHECK && !per_user()><input type="checkbox"
                                prop:checked=move || checks.with(|c| c.iter().any(|x| x == v))
                                on:change=move |ev| {
                                    let on = event_target_checked(&ev);
                                    checks.update(|c| { c.retain(|x| x != v); if on { c.push(v.to_string()); } });
                                } />
                                <span>{*l}<small>{*help}</small></span></label>
                        }).collect_view()}</div>
                    </div>
                </Show>
                <div class="field narrow mt-10">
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
                <p class="warn-text gap-above">"This installs on this computer, with administrator rights. Prefer Windows Sandbox or a test machine."</p>
            </Show>
            <Show when=move || !session_mode() fallback=session_card>
                <div class="row-actions">
                    <button class="btn primary" type="button" title="Run test (Ctrl+T)" prop:disabled=move || cannot_run() || unbuilt() on:click=move |_| c.test(false)>
                        {move || if running.get() { "Running…" } else { "Run test" }}</button>
                    <button class="btn" type="button" prop:disabled=cannot_run on:click=move |_| c.build_and_test()
                        title="Builds first, then runs the test in Windows Sandbox (Ctrl+Shift+B)">"Build and test"</button>
                    <Show when=move || place.get() == "sandbox" && !running.get()>
                        <button class="btn danger" type="button" title="Closes a Windows Sandbox that is still open, such as one kept open after a test; Windows runs one at a time"
                            on:click=move |_| c.confirm_danger(
                                "Close the open sandbox",
                                "Every open Windows Sandbox is closed, also one you started yourself, and what is in it is lost.",
                                "Close the sandbox",
                                move || spawn_local(async move {
                                    match api::call::<(usize, bool)>("stop_sandboxes", json!({})).await {
                                        Ok((n, left)) => {
                                            c.say(match (n, left) {
                                                (_, true) => "A sandbox window is still open that adtwrap cannot close; close it yourself".to_string(),
                                                (0, false) => "No Windows Sandbox is open".to_string(),
                                                (n, false) => format!("Closed {n} Windows Sandbox(es)"),
                                            });
                                            c.load_tests();
                                        }
                                        Err(e) => c.say(e),
                                    }
                                }),
                            )>"Close the open sandbox…"</button>
                    </Show>
                    <Show when=move || c.building.get() && c.test_after_build.get()>
                        <button class="btn" type="button" on:click=move |_| c.test_after_build.set(false)
                            title="The build finishes and is kept; the test is not started">"Cancel test"</button>
                    </Show>
                    <Show when=move || running.get() && place.get() == "sandbox">
                        <button class="btn" type="button" prop:disabled=cancelling on:click=cancel
                            title="Stops the run and closes the sandbox; nothing is recorded">
                            {move || if cancelling.get() { "Cancelling…" } else { "Cancel" }}</button>
                    </Show>
                    <span class="hint elapsed">{move || match c.running_for(c.test_timer) {
                        Some(t) => format!("Running for {t}"),
                        None if c.building.get() && c.test_after_build.get() => "Building; the test starts when the build is done.".into(),
                        None if c.building.get() => "Building; no test follows.".into(),
                        None if unbuilt() => "Build first: there is no release to test yet. Build and test does both.".into(),
                        None => "Runs the last build. Results go into PACKAGING-REPORT.md.".into(),
                    }}</span>
                </div>
            </Show>
            {log_view(c.test_log, test_line)}
            {move || c.test_error.get().map(|e| view! { <p class="err-text gap-above">{e}</p> })}
        </section>
        <section class="group">
            <h3>"Runs"</h3>
            {runs}
        </section>
        {cleanup_section()}
        <Show when=move || !ignored().is_empty()>
            <section class="group">
                <h3>"Ignored by this package"</h3>
                <p class="note">"Footprint entries that may stay or are not the package's doing. The company's own list is .adtwrap\\footprint-ignore.txt."</p>
                <ul class="fp-ignored">{move || ignored().into_iter().enumerate().map(|(i, p)| view! {
                    <li><code>{p}</code>
                        <button aria-label="Stop ignoring this" type="button" class="btn small" prop:disabled=move || c.read_only()
                            on:click=move |_| c.remove("Removed from the ignore list", |p| { if i < p.test.ignore.len() { p.test.ignore.remove(i); } })>"Remove"</button></li>
                }).collect_view()}</ul>
            </section>
        </Show>
    }
}

/// Adds `pattern` to the company's footprint ignore list and judges the recorded runs of
/// the package in `dir` again.
fn ignore_for_company(c: Ctx, dir: String, pattern: String) {
    spawn_local(async move {
        match api::call::<Vec<TestRun>>(
            "ignore_for_company",
            json!({ "project_dir": dir.clone(), "pattern": pattern }),
        )
        .await
        {
            Ok(runs) => {
                c.say("Added to the company's ignore list");
                if c.project_dir().as_deref() == Some(dir.as_str()) {
                    c.test_info.update(|i| {
                        if let Some(i) = i {
                            i.runs = runs;
                        }
                    });
                }
            }
            Err(e) => c.fail(e),
        }
    });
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
                // Many steps at once: asked first.
                let add_all = move |_| {
                    let all = all.clone();
                    let new = all.iter().filter(|a| !in_use(a)).count();
                    if new == 0 {
                        c.say("They are all in the uninstall already");
                        return;
                    }
                    c.confirm(
                        "Add all to the uninstall",
                        format!("{new} step(s) go into Post-Uninstall, to remove what the last sandbox uninstall left behind."),
                        format!("Add {new} step(s)"),
                        move || {
                            let all = all.clone();
                            c.edit(move |p| {
                                for a in all {
                                    if !p.uninstall.iter().any(|u| same(u, &a)) {
                                        p.uninstall.push(a);
                                    }
                                }
                            });
                            c.note(format!(
                                "{}: {new} cleanup step(s) added to Post-Uninstall; build and test again",
                                c.package_name()
                            ));
                        },
                    );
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
                    <section class="group">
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

/// What went wrong in the steps of a test run. A step counts by its check when it has one
/// (an uninstall of nothing may end with 1605), else by its exit code; an uninstall that
/// left something behind counts too.
struct Problems<'a> {
    failed: usize,
    left: u32,
    checks: Vec<&'a str>,
}

impl<'a> Problems<'a> {
    fn of(runs: &'a [TestRun]) -> Self {
        Self {
            failed: runs
                .iter()
                .filter(|t| t.check.is_none() && !matches!(t.exit_code, 0 | 1641 | 3010))
                .count(),
            left: runs
                .iter()
                .filter_map(|t| t.footprint.as_ref())
                .filter(|f| f.verdict == Verdict::LeftBehind)
                .map(|f| f.total)
                .sum(),
            checks: runs
                .iter()
                .filter_map(|t| t.check.as_ref())
                .filter(|ch| !ch.passed)
                .map(|ch| ch.name.as_str())
                .collect(),
        }
    }
}

/// How the last test went, for the rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    /// Every step succeeded, but the uninstall left something behind.
    LeftBehind,
    Failed,
}

/// The outcome of the last test among the recorded runs: the steps recorded at the same
/// time as the last one. None before the first.
pub fn outcome(runs: &[TestRun]) -> Option<Outcome> {
    let when = &runs.last()?.when;
    let first = runs
        .iter()
        .rposition(|t| t.when != *when)
        .map_or(0, |i| i + 1);
    let p = Problems::of(&runs[first..]);
    Some(if p.failed > 0 || !p.checks.is_empty() {
        Outcome::Failed
    } else if p.left > 0 {
        Outcome::LeftBehind
    } else {
        Outcome::Passed
    })
}

/// The last install and uninstall in Windows Sandbox, for Publish's checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cycle {
    /// When the install ran, `yyyy-MM-dd HH:mm`.
    pub when: String,
    /// A step from the install to the uninstall failed, or one of their checks.
    pub failed: bool,
    /// What the uninstall left behind; None when leftovers were not checked.
    pub left: Option<u32>,
    /// Whether detection found the app after the install and not after the uninstall;
    /// None when it was not checked.
    pub detected: Option<bool>,
    /// What detection said after the install and after the uninstall.
    pub detection: (String, String),
}

/// The last uninstall in Windows Sandbox and the install before it, with what ran between
/// them; None when there is no such pair. Steps with a check of their own (an uninstall
/// of nothing, a second install) are not the pair.
pub fn cycle(runs: &[TestRun]) -> Option<Cycle> {
    let plain = |t: &TestRun, kind: &str| {
        t.place.starts_with("Windows Sandbox") && t.kind == kind && t.check.is_none()
    };
    let u = runs.iter().rposition(|t| plain(t, "Uninstall"))?;
    let i = runs[..u].iter().rposition(|t| plain(t, "Install"))?;
    let (install, uninstall) = (&runs[i], &runs[u]);
    let between: Vec<TestRun> = runs[i..=u]
        .iter()
        .filter(|t| t.place.starts_with("Windows Sandbox"))
        .cloned()
        .collect();
    let p = Problems::of(&between);
    fn said(t: &TestRun) -> &str {
        t.detection.split(';').next().unwrap_or_default().trim()
    }
    let detected = match (said(install), said(uninstall)) {
        ("not checked", _) | (_, "not checked") | ("", _) | (_, "") => None,
        (a, b) => Some(a == "installed" && b == "not installed"),
    };
    Some(Cycle {
        when: install.when.clone(),
        failed: p.failed > 0 || !p.checks.is_empty(),
        left: uninstall.footprint.as_ref().map(|f| {
            if f.verdict == Verdict::LeftBehind {
                f.total
            } else {
                0
            }
        }),
        detected,
        detection: (said(install).to_string(), said(uninstall).to_string()),
    })
}

/// The message after a test run: what failed, or that nothing did.
pub fn summary(runs: &[TestRun]) -> String {
    let Problems {
        failed,
        left,
        checks,
    } = Problems::of(runs);
    let mut parts = Vec::new();
    if failed > 0 {
        parts.push(format!("{failed} step(s) failed"));
    }
    if left > 0 {
        parts.push(format!("left behind: {left} item(s)"));
    }
    if !checks.is_empty() {
        parts.push(format!("check failed: {}", checks.join(", ")));
    }
    if parts.is_empty() {
        "Test run finished".into()
    } else {
        format!("Test run finished with problems: {}", parts.join("; "))
    }
}

/// The scenarios a sandbox run can check as well: value, label, help.
pub(crate) const CHECKS: &[(&str, &str, &str)] = &[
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

#[cfg(test)]
mod tests {
    use super::*;

    fn run(exit_code: i64, extra: serde_json::Value) -> TestRun {
        let mut v = json!({ "when": "", "place": "sandbox", "kind": "Install", "mode": "Silent",
            "exit_code": exit_code, "detection": "" });
        if let (Some(v), Some(extra)) = (v.as_object_mut(), extra.as_object()) {
            v.extend(extra.clone());
        }
        serde_json::from_value(v).unwrap()
    }

    fn footprint(verdict: &str, total: u32) -> serde_json::Value {
        json!({ "footprint": { "verdict": verdict, "counts": [], "total": total, "lines": [] } })
    }

    #[test]
    fn a_clean_run_is_a_success() {
        let runs = [
            run(0, footprint("changes", 12)),
            run(3010, footprint("clean", 0)),
        ];
        assert_eq!(summary(&runs), "Test run finished");
    }

    #[test]
    fn leftovers_and_failed_checks_are_not_a_success() {
        let runs = [
            run(0, json!({})),
            run(0, footprint("left_behind", 4)),
            run(
                1605,
                json!({ "check": { "name": "Repair", "passed": false, "detail": "" } }),
            ),
        ];
        assert_eq!(
            summary(&runs),
            "Test run finished with problems: left behind: 4 item(s); check failed: Repair"
        );
    }

    #[test]
    fn the_last_test_is_the_runs_recorded_with_the_last() {
        let at = |when: &str, mut t: TestRun| {
            t.when = when.into();
            t
        };
        assert_eq!(outcome(&[]), None);
        let runs = [
            at("10:00", run(1603, json!({}))),
            at("11:00", run(0, json!({}))),
            at("11:00", run(0, footprint("clean", 0))),
        ];
        assert_eq!(outcome(&runs), Some(Outcome::Passed));
        let runs = [
            at("10:00", run(0, json!({}))),
            at("11:00", run(0, footprint("left_behind", 2))),
        ];
        assert_eq!(outcome(&runs), Some(Outcome::LeftBehind));
        let runs = [
            at("10:00", run(0, json!({}))),
            at("11:00", run(1603, json!({}))),
        ];
        assert_eq!(outcome(&runs), Some(Outcome::Failed));
    }

    #[test]
    fn the_cycle_is_the_last_sandbox_install_and_uninstall() {
        let step = |kind: &str, exit_code: i64, detection: &str, extra: serde_json::Value| {
            let mut t = run(exit_code, extra);
            t.place = "Windows Sandbox".into();
            t.kind = kind.into();
            t.detection = detection.into();
            t
        };
        assert_eq!(cycle(&[]), None);
        let missing = json!({ "check": { "name": "Uninstall when nothing is installed", "passed": true, "detail": "" } });
        // An uninstall of nothing first is not the pair.
        let runs = [
            step("Uninstall", 1605, "not installed", missing.clone()),
            step("Install", 0, "installed", json!({})),
        ];
        assert_eq!(cycle(&runs), None);
        let runs = [
            step("Uninstall", 1605, "not installed", missing),
            step("Install", 0, "installed", footprint("changes", 12)),
            step("Uninstall", 0, "not installed", footprint("clean", 0)),
        ];
        let c = cycle(&runs).unwrap();
        assert!(!c.failed);
        assert_eq!((c.left, c.detected), (Some(0), Some(true)));
        // Detection that still finds the app, leftovers not checked.
        let mut local = step("Install", 0, "installed", json!({}));
        local.place = "This machine".into();
        let runs = [
            step("Install", 0, "installed", json!({})),
            step("Uninstall", 0, "installed", json!({})),
            local,
        ];
        let c = cycle(&runs).unwrap();
        assert_eq!((c.left, c.detected), (None, Some(false)));
        // A failed step between them fails the pair; leftovers are counted.
        let runs = [
            step("Install", 0, "installed", json!({})),
            step("Repair", 1603, "installed", json!({})),
            step("Uninstall", 0, "not installed", footprint("left_behind", 3)),
        ];
        let c = cycle(&runs).unwrap();
        assert!(c.failed);
        assert_eq!(c.left, Some(3));
    }

    #[test]
    fn a_passed_check_counts_over_its_exit_code() {
        let runs = [
            run(
                1605,
                json!({ "check": { "name": "Uninstall when nothing is installed", "passed": true, "detail": "" } }),
            ),
            run(1603, json!({})),
        ];
        assert_eq!(
            summary(&runs),
            "Test run finished with problems: 1 step(s) failed"
        );
    }
}
