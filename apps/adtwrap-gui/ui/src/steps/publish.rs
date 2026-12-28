//! 12 Publish: hand the build to Configuration Manager, Intune and Workspace ONE, after a
//! look at whether it is ready.

use adtwrap_types::Severity;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::{diag_list, head};
use crate::api;
use crate::dto::{IntuneOutcome, IntuneStatus, IntuneValue};
use crate::menu;
use crate::state::{Ctx, PublishPane, Published, Step, View, ctx};
use crate::widgets::log_view;

/// Where a checklist row stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Done,
    /// Not done yet: not built, not tested, no notes.
    Open,
    /// Done and found wanting: errors, a failed test, leftovers.
    Problem,
}

/// Where a row's link goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fix {
    Step(Step),
    /// A diagnostic location, shown as a problem in the list is.
    Jump(String),
}

/// One row of the Ready to publish checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub mark: Mark,
    pub text: String,
    /// The link's text and where it goes; none while the row is done.
    pub fix: Option<(&'static str, Fix)>,
}

fn check(mark: Mark, text: impl Into<String>, fix: Option<(&'static str, Fix)>) -> Check {
    Check {
        mark,
        text: text.into(),
        fix,
    }
}

/// Whether NOTES.md has anything beyond the template's headings.
pub fn notes_written(text: &str) -> bool {
    text.lines()
        .map(str::trim)
        .any(|l| !l.is_empty() && !l.starts_with('#'))
}

/// The checklist for the package open: errors, detection, the build, the last sandbox
/// test, detection in that test and the handover notes. It warns; publishing is never
/// blocked by it.
pub fn readiness(c: Ctx) -> Vec<Check> {
    let mut out = Vec::new();
    let go = |label: &'static str, step: Step| Some((label, Fix::Step(step)));

    // Errors; warnings do not count against it, they are listed under the row.
    let (errors, warnings, first_error) = c.preview.with(|p| match p {
        None => (None, 0, None),
        Some(p) => {
            let first = p
                .diagnostics
                .iter()
                .find(|d| d.severity == Severity::Error)
                .map(|d| d.location.clone());
            let e = p
                .diagnostics
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .count();
            (Some(e), p.diagnostics.len() - e, first)
        }
    });
    out.push(match errors {
        None => check(Mark::Open, "Checking the package…", None),
        Some(0) if warnings == 0 => check(Mark::Done, "No errors or warnings", None),
        Some(0) => check(
            Mark::Done,
            format!("No errors; {warnings} warning(s), listed below"),
            None,
        ),
        Some(e) => check(
            Mark::Problem,
            format!("{e} error(s): the package cannot be built"),
            first_error.map(|at| ("Show the first", Fix::Jump(at))),
        ),
    });

    let rules = c.project.with(|p| {
        p.as_ref().map_or(0, |p| {
            p.detection.len() + p.variants.iter().map(|v| v.detection.len()).sum::<usize>()
        })
    });
    out.push(if rules == 0 {
        check(
            Mark::Problem,
            "No detection rule: the deployment tools cannot tell whether it is installed",
            go("Add one", Step::Detection),
        )
    } else {
        check(Mark::Done, format!("{rules} detection rule(s)"), None)
    });

    let release = c.release.get();
    let build = go("Build", Step::Build);
    out.push(if c.building.get() {
        check(Mark::Open, "Building…", None)
    } else if c.build_result.with(|r| matches!(r, Some(Err(_)))) {
        check(
            Mark::Problem,
            "The last build failed",
            go("Show", Step::Build),
        )
    } else {
        let current = c.built.with(|b| {
            b.as_ref()
                .map(|b| c.project.with(|p| p.as_ref() == Some(b)))
        });
        match current.or_else(|| release.as_ref().and_then(|r| r.release_current)) {
            Some(true) => check(
                Mark::Done,
                "The release is built from the package as it is now",
                None,
            ),
            Some(false) => check(Mark::Problem, "Changed since the last build", build),
            None => check(Mark::Open, "Not built yet", build),
        }
    });

    let test = go("Test", Step::Test);
    let cycle = c
        .test_info
        .with(|i| i.as_ref().map(|i| super::cycle(&i.runs)));
    let built_at = release.as_ref().and_then(|r| r.built_at.clone());
    out.push(match &cycle {
        _ if c.test_running.get() => check(Mark::Open, "Testing…", None),
        None => check(Mark::Open, "Reading the test runs…", None),
        Some(None) => check(
            Mark::Open,
            "Not installed and uninstalled in Windows Sandbox yet",
            test.clone(),
        ),
        Some(Some(t)) if built_at.as_ref().is_some_and(|b| *b > t.when) => check(
            Mark::Open,
            format!(
                "The last sandbox test ({}) is older than the build; test this build",
                t.when
            ),
            test.clone(),
        ),
        Some(Some(t)) if t.failed => check(
            Mark::Problem,
            format!("The last sandbox install and uninstall ({}) failed", t.when),
            go("Show", Step::Test),
        ),
        Some(Some(t)) => match t.left {
            Some(0) => check(
                Mark::Done,
                format!(
                    "Installed and uninstalled cleanly in Windows Sandbox ({})",
                    t.when
                ),
                None,
            ),
            Some(n) => check(
                Mark::Problem,
                format!("The uninstall ({}) left {n} item(s) behind", t.when),
                go("Clean up", Step::Test),
            ),
            None => check(
                Mark::Open,
                format!(
                    "Installed and uninstalled ({}), but leftovers were not checked",
                    t.when
                ),
                test.clone(),
            ),
        },
    });

    out.push(match cycle.flatten() {
        None => check(
            Mark::Open,
            "Detection not checked by a test yet",
            test.clone(),
        ),
        Some(t) => match t.detected {
            Some(true) => check(
                Mark::Done,
                "Detection found the app after the install and not after the uninstall",
                None,
            ),
            Some(false) => check(
                Mark::Problem,
                format!(
                    "Detection said \"{}\" after the install and \"{}\" after the uninstall",
                    t.detection.0, t.detection.1
                ),
                go("Detection", Step::Detection),
            ),
            None => check(Mark::Open, "Detection was not checked in the test", test),
        },
    });

    // The notes are read as last typed; saving them changes the state, so this follows.
    c.notes_state.track();
    c.open.track();
    out.push(if notes_written(&c.notes()) {
        check(Mark::Done, "NOTES.md has notes for the next packager", None)
    } else {
        check(
            Mark::Open,
            "NOTES.md is still the empty template: write the handover",
            go("Write", Step::Documentation),
        )
    });
    out
}

/// What the rail's Publish dot says: its class and the checklist in short.
pub fn rail_state(c: Ctx) -> (&'static str, String) {
    if c.published.get() {
        return ("dot ok", "Published in this session".into());
    }
    let checks = readiness(c);
    let left: Vec<&Check> = checks.iter().filter(|x| x.mark != Mark::Done).collect();
    if left.is_empty() {
        return ("dot ok", "Ready to publish".into());
    }
    let lines: Vec<String> = left
        .iter()
        .map(|x| {
            let sign = if x.mark == Mark::Problem {
                "✗"
            } else {
                "○"
            };
            format!("{sign} {}", x.text)
        })
        .collect();
    let class = if left.iter().any(|x| x.mark == Mark::Problem) {
        "dot warn"
    } else {
        "dot"
    };
    (
        class,
        format!(
            "{} of {} checks done\n{}",
            checks.len() - left.len(),
            checks.len(),
            lines.join("\n")
        ),
    )
}

/// Goes where a checklist row's link points.
fn follow(c: Ctx, fix: Fix) {
    match fix {
        Fix::Jump(at) => c.jump(&at),
        Fix::Step(s) => {
            c.view.set(View::Editor);
            c.step.set(s);
        }
    }
}

/// `text` ending as a sentence, so the link after it stands apart.
fn sentence(text: &str) -> String {
    if text.ends_with(['.', '!', '?', ':']) {
        text.to_string()
    } else {
        format!("{text}.")
    }
}

/// The "Next: …" line at the end of a step (`here`): the first row of the checklist that is
/// not done and points to another step, with its link; Publish once every row is done.
/// Nothing while the only rows left wait for something running. A pointer, never a gate.
pub fn next_line(here: Step) -> impl IntoView {
    let c = ctx();
    let next = Memo::new(move |_| {
        let checks = readiness(c);
        if checks.iter().all(|x| x.mark == Mark::Done) {
            return Some((
                "every check is done.".to_string(),
                ("Publish", Fix::Step(Step::Publish)),
            ));
        }
        checks
            .into_iter()
            .filter(|x| x.mark != Mark::Done)
            .find_map(|x| {
                let fix = x.fix?;
                (fix.1 != Fix::Step(here)).then_some((x.text, fix))
            })
    });
    move || {
        next.get().map(|(text, (label, fix))| {
            let publish = fix == Fix::Step(Step::Publish);
            view! {
                <p class="next-line" data-feature=publish.then_some("publish")>
                    <b>"Next: "</b>{sentence(&text)}" "
                    <button type="button" class="linkbtn" on:click=move |_| follow(c, fix.clone())>{label}</button>
                </p>
            }
        })
    }
}

/// The Ready to publish checklist.
fn checklist() -> impl IntoView {
    let c = ctx();
    let checks = Memo::new(move |_| readiness(c));
    let warnings = move || {
        c.preview.with(|p| {
            p.iter()
                .flat_map(|p| p.diagnostics.iter())
                .filter(|d| d.severity == Severity::Warning)
                .cloned()
                .collect::<Vec<_>>()
        })
    };
    let follow = move |fix: Fix| follow(c, fix);
    let rows = move || {
        checks
            .get()
            .into_iter()
            .enumerate()
            .map(|(n, x)| {
                let (class, sign, label) = match x.mark {
                    Mark::Done => ("done", "✓", "done"),
                    Mark::Open => ("open", "○", "to do"),
                    Mark::Problem => ("problem", "!", "problem"),
                };
                let link = x.fix.clone().map(|(text, fix)| {
                    view! { <button type="button" class="linkbtn" on:click=move |_| follow(fix.clone())>{text}</button> }
                });
                // The warnings go under the first row, the one about problems.
                let listed = (n == 0)
                    .then(warnings)
                    .filter(|w| !w.is_empty())
                    .map(|w| view! { <div class="ready-warnings">{diag_list(w)}</div> });
                view! {
                    <li class=class>
                        <span class="mark" role="img" aria-label=label>{sign}</span>
                        <span class="text">{x.text}</span>
                        {link}
                        {listed}
                    </li>
                }
            })
            .collect_view()
    };
    let summary = move || {
        checks.with(|list| {
            let open = list.iter().filter(|x| x.mark != Mark::Done).count();
            if open == 0 {
                view! { <span class="badge ok">"ready"</span> }.into_any()
            } else {
                view! { <span class="badge warn">{format!("{open} of {} open", list.len())}</span> }
                    .into_any()
            }
        })
    };
    view! {
        <section class="group">
            <h3>"Ready to publish"{summary}</h3>
            <ul class="ready">{rows}</ul>
            <p class="note">"A reminder, not a gate: you can publish whatever it says."</p>
        </section>
    }
}

/// Review and approval of the current build. An approval covers one build: a new build
/// needs a new one. Where the company requires it, publishing waits for an approval by
/// someone other than the packager who built it.
fn approval() -> impl IntoView {
    let c = ctx();
    let view_state = RwSignal::new(None::<serde_json::Value>);
    let note = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    if let Some(dir) = c.project_dir() {
        spawn_local(async move {
            match api::call::<serde_json::Value>("approval_state", json!({ "project_dir": dir }))
                .await
            {
                Ok(v) => view_state.try_set(Some(v)),
                Err(e) => {
                    c.say(e);
                    None
                }
            };
        });
    }
    let approve = move |_| {
        let Some(dir) = c.project_dir() else { return };
        busy.set(true);
        let text = note.get_untracked();
        // What this card shows, which is what gets approved.
        let shown = view_state
            .with_untracked(|v| v.as_ref().map(|v| v["about"]["manifest_sha256"].clone()));
        spawn_local(async move {
            c.save_now().await;
            let project = c.project.get_untracked();
            match api::call::<serde_json::Value>(
                "approve",
                json!({ "project_dir": dir, "note": text, "manifest_sha256": shown, "project": project }),
            )
            .await
            {
                Ok(v) => {
                    view_state.try_set(Some(v));
                    note.try_set(String::new());
                    c.say("Approved");
                    // The button that had focus is gone: focus goes to what it says now.
                    request_animation_frame(|| {
                        use wasm_bindgen::JsCast;
                        if let Some(el) = web_sys::window()
                            .and_then(|w| w.document())
                            .and_then(|d| d.get_element_by_id("approval-status"))
                            .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
                        {
                            let _ = el.focus();
                        }
                    });
                }
                Err(e) => {
                    c.say(e);
                    // It may have been built again: the card shows the build there is now.
                    if let Ok(v) = api::call::<serde_json::Value>(
                        "approval_state",
                        json!({ "project_dir": dir }),
                    )
                    .await
                    {
                        view_state.try_set(Some(v));
                    }
                }
            }
            busy.try_set(false);
        });
    };
    let s = |v: &serde_json::Value, k: &str| {
        v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
    };
    let body = move || {
        let Some(v) = view_state.get() else {
            return view! { <p class="hint">"Reading…"</p> }.into_any();
        };
        let required = v.get("required").and_then(|x| x.as_bool()).unwrap_or(false);
        let user = s(&v, "user");
        let a = v.get("approval").cloned().unwrap_or_default();
        let built_by = s(&v, "built_by");
        let (class, text) = match s(&v, "state").as_str() {
            "not_built" => (
                "badge",
                "Build the package first; an approval covers one build.".to_string(),
            ),
            "approved" => (
                "badge ok",
                format!(
                    "Approved by {} on {}{}",
                    s(&a, "by"),
                    s(&a, "at").get(..16).unwrap_or("").replace('T', " "),
                    match s(&a, "note") {
                        n if n.is_empty() => String::new(),
                        n => format!(": {n}"),
                    }
                ),
            ),
            "unverified" => ("badge warn", format!("Not approved: {}.", s(&v, "why"))),
            "stale" => (
                "badge warn",
                format!("{} approved an earlier build, not this one.", s(&a, "by")),
            ),
            _ => (
                "badge warn",
                format!("Not approved yet. Built by {built_by}."),
            ),
        };
        let built = s(&v, "state") != "not_built";
        // Accounts, as the check that refuses it compares; a build without one is built
        // again before anyone approves it.
        let built_account = s(&v, "built_account");
        let own = required
            && (built_account.is_empty()
                || built_account
                    .trim()
                    .eq_ignore_ascii_case(s(&v, "account").trim()));
        let open = built && !own && s(&v, "state") != "approved";
        // Where an approval is required, only those the company lists can give one.
        let listed = !required || v.get("reviewer").and_then(|x| x.as_bool()).unwrap_or(false);
        let can = open && listed && !c.read_only();
        let about: Vec<String> = v["about"]["lines"]
            .as_array()
            .map(|l| {
                l.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        view! {
            <p><span id="approval-status" tabindex="-1" class=class>{text}</span></p>
            {required.then(|| view! { <p class="note">"The company requires an approval by someone other than the packager who built it before publishing."</p> })}
            {(own && s(&v, "state") != "approved").then(|| view! { <p class="hint">{if built_account.is_empty() { "Build the package again before it is approved: this build does not say which Windows account built it.".to_string() } else { format!("You built this package ({user}); someone else approves it.") }}</p> })}
            {(open && !listed).then(|| view! { <p class="hint">"You are not one of the company's reviewers. Settings › Publishing › Review shows who is, and makes the certificate a reviewer signs with."</p> })}
            {built.then(|| about.into_iter().map(|l| view! { <p class="hint">{l}</p> }).collect_view())}
            <Show when=move || can>
                <div class="grid mt-12">
                    <div class="field wide">
                        <label for="approval-note">"What you reviewed (optional)"</label>
                        <input id="approval-note" type="text" prop:value=move || note.get()
                            on:input=move |ev| note.set(event_target_value(&ev)) />
                    </div>
                </div>
                <div class="row-actions">
                    <button type="button" class="btn small" prop:disabled=move || busy.get() on:click=approve>
                        {let user = user.clone(); move || if busy.get() { if required { "Comparing the build with the project…" } else { "Approving…" }.to_string() } else { format!("Approve as {user}") }}</button>
                </div>
            </Show>
        }
        .into_any()
    };
    view! {
        <section class="group">
            <h3>"Review and approval"</h3>
            {body}
            <p class="note">"The approval holds the SHA-256 of the build's manifest, which lists every file of the release. The packaging report records it. Where the company requires one, the build is first made again on the reviewer's computer and compared, and the reviewer signs it with their own certificate."</p>
        </section>
    }
}

/// Under the publish button: a link to the log in the pane, while the publish from this
/// card runs or after it.
fn see_log(target: &'static str) -> impl IntoView {
    let c = ctx();
    move || {
        let ours = c.publish_target.get() == target;
        let any = c.publishing.get() || c.publish_log.with(|l| !l.is_empty());
        (ours && any && c.publish_pane.get() != PublishPane::Log).then(|| {
            view! {
                <p class="note"><button type="button" class="linkbtn" on:click=move |_| c.publish_pane.set(PublishPane::Log)>
                    {move || if c.publishing.get() { "Follow the publish under Log" } else { "See the log of the publish" }}</button></p>
            }
        })
    }
}

/// The tool the Publish step shows: the tab chosen, or the first tool in use when that one
/// is not.
fn shown_tool(c: Ctx) -> &'static str {
    let tools = c.tools();
    let chosen = c.publish_tab.get();
    if tools.contains(&chosen) {
        chosen
    } else {
        tools.first().copied().unwrap_or("sccm")
    }
}

/// The pane beside the Publish step: the app as the chosen tool gets it, the publish and
/// its log, or the live preview of the files.
pub fn side_pane() -> impl IntoView {
    let c = ctx();
    let busy = Signal::derive(move || c.publishing.get());
    crate::script::pane_frame(
        "Publish",
        c.publish_pane,
        vec![
            (PublishPane::Preview, "Preview", None),
            (PublishPane::Log, "Log", Some(busy)),
            (PublishPane::Script, "Script", None),
        ],
        move |p| match p {
            PublishPane::Preview => preview(c).into_any(),
            PublishPane::Log => publish_log_view(c).into_any(),
            PublishPane::Script => view! { <crate::script::ScriptPane /> }.into_any(),
        },
    )
}

/// The values as text, page by page, for Copy all.
fn values_text(values: &[IntuneValue]) -> String {
    let mut text = String::new();
    let mut page = "";
    for v in values {
        if v.page != page {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&format!("{}\n", v.page));
            page = &v.page;
        }
        if v.value.contains('\n') {
            text.push_str(&format!("{}:\n{}\n", v.label, v.value));
        } else {
            text.push_str(&format!("{}: {}\n", v.label, v.value));
        }
    }
    text
}

/// The app as the tool chosen on the left gets it: every value, page by page as its
/// console asks for them, each with Copy.
fn preview(c: Ctx) -> impl IntoView {
    move || {
        let tool = shown_tool(c);
        let values = c.release.with(|i| {
            i.as_ref().map(|i| match tool {
                "intune" => i.intune_values.clone(),
                "sccm" => i.sccm_values.clone(),
                _ => Vec::new(),
            })
        });
        let Some(values) = values else {
            return view! { <div class="side-body"><p class="note">"Reading the package…"</p></div> }.into_any();
        };
        if values.is_empty() {
            let text = match tool {
                "workspaceone" => {
                    "Workspace ONE takes the zip and the detection script; the Workspace ONE section of README-DEPLOY.md lists the commands and settings to enter in the UEM console."
                }
                _ => {
                    "No deployment tool is in use for the company. Settings › Company turns them on."
                }
            };
            return view! { <div class="side-body"><p class="note">{text}</p></div> }.into_any();
        }
        let (title, lede) = match tool {
            "intune" => (
                "In Intune",
                "The Win32 app as Publish to Intune makes it; to add it by hand, Apps › Windows › Add › Windows app (Win32), and copy each value into its field.",
            ),
            _ => (
                "In Configuration Manager",
                "The application as Publish-SCCM.ps1 makes it, page by page as the console shows it. Paths are relative to the package folder.",
            ),
        };
        let all = values_text(&values);
        let copied_all = format!("Copied all {} values", tool_title(tool));
        let mut pages: Vec<(String, Vec<IntuneValue>)> = Vec::new();
        for v in values {
            match pages.last_mut() {
                Some((p, list)) if *p == v.page => list.push(v),
                _ => pages.push((v.page.clone(), vec![v])),
            }
        }
        let pages = pages
            .into_iter()
            .map(|(page, list)| {
                let rows = list
                    .into_iter()
                    .map(|v| {
                        let IntuneValue { label, value, .. } = v;
                        let copied = format!("Copied {label}");
                        let aria = format!("Copy {label}");
                        let text = value.clone();
                        view! {
                            <dt>{label}</dt>
                            <dd>
                                <span class="pv-value">{value}</span>
                                <button type="button" class="btn small pv-copy" aria-label=aria title="Copy"
                                    on:click=move |_| { menu::copy(text.clone()); c.say(copied.clone()) }>"Copy"</button>
                            </dd>
                        }
                    })
                    .collect_view();
                view! {
                    <section class="pv-page">
                        <h4>{page}</h4>
                        <dl class="pv-values">{rows}</dl>
                    </section>
                }
            })
            .collect_view();
        view! {
            <div class="side-body">
                <div class="run-head">
                    <div><h3>{title}</h3><p class="hint">{lede}</p></div>
                    <button type="button" class="btn small" on:click=move |_| { menu::copy(all.clone()); c.say(copied_all.clone()) }>"Copy all"</button>
                </div>
                {pages}
            </div>
        }
        .into_any()
    }
}

/// The publish going on, or the last one of this window: how far it is, its log and how
/// it ended.
fn publish_log_view(c: Ctx) -> impl IntoView {
    // A Memo, so the body is made again only when this changes, not on every line or
    // tick of the clock: a log scrolled up stays put.
    let status = Memo::new(move |_| {
        let tool = tool_title(c.publish_target.get());
        if c.publishing.get() {
            Some(format!("Publishing to {tool}"))
        } else if c.publish_log.with(|l| !l.is_empty()) {
            Some(format!("The last publish to {tool} in this window"))
        } else {
            None
        }
    });
    move || {
        match status.get() {
        None => view! {
            <div class="side-body"><p class="note">"No publish yet in this window. Publish, or run the dry run: its steps follow here as it runs, then how it ended."</p></div>
        }
        .into_any(),
        Some(what) => view! {
            <div class="side-body live">
                <p class="live-head"><strong>{what}</strong>{move || c.running_for(c.publish_timer).map(|t| view! { " "<span class="hint elapsed">{t}</span> })}</p>
                {move || (c.publishing.get() && c.publish_target.get() == "intune").then(|| c.intune_upload.get()).flatten().map(|(done, total)| view! {
                    <div class="upload">
                        <progress max=total.to_string() value=done.to_string()></progress>
                        <span class="hint">{format!("Uploaded {} of {}", megabytes(done), megabytes(total))}</span>
                    </div>
                })}
                {log_view(c.publish_log, publish_line)}
                {move || {
                    let target = c.publish_target.get();
                    (!c.publishing.get()).then(|| result(target))
                }}
            </div>
        }
        .into_any(),
    }
    }
}

/// The size of `bytes` for people: `12.4 MB`.
fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

/// Warnings and failures stand out in a publish log, adtwrap's own lines stand back.
fn publish_line(line: &str) -> &'static str {
    if line.starts_with("Warning:")
        || line.starts_with("adtwrap: failed")
        || line.starts_with("WARNING:")
    {
        "warn"
    } else if line.starts_with("adtwrap:") {
        "dim"
    } else if line.starts_with("Created ")
        || line.starts_with("Moved ")
        || line.starts_with("Deployed ")
    {
        "ok"
    } else {
        ""
    }
}

/// The checklist rows not done yet, for the question before a publish.
fn open_checks(c: Ctx) -> String {
    let left: Vec<String> = untrack(|| readiness(c))
        .into_iter()
        .filter(|x| x.mark != Mark::Done)
        .map(|x| {
            let sign = if x.mark == Mark::Problem {
                "✗"
            } else {
                "○"
            };
            format!("{sign} {}", x.text)
        })
        .collect();
    if left.is_empty() {
        "Ready to publish: every check is done.".into()
    } else {
        format!(
            "Not done yet (a reminder, not a gate):\n{}",
            left.join("\n")
        )
    }
}

/// How the last publish from the card of `target` (`sccm`, `intune`) ended: what it did, or
/// why it did not, until the next one starts.
fn result(target: &'static str) -> impl IntoView {
    let c = ctx();
    let open_app = move |id: String| {
        spawn_local(async move {
            if let Err(e) = api::run("open_intune_app", json!({ "app_id": id })).await {
                c.fail(e);
            }
        });
    };
    move || {
        (c.publish_target.get() == target)
            .then(|| c.publish_result.get())
            .flatten()
            .map(|r| match r {
                Ok(p) => view! {
                    <p class="note gap-above">{p.text}</p>
                    {p.warnings.into_iter().map(|w| view! { <p class="warn-text" style="margin:4px 0 0">{w}</p> }).collect_view()}
                    {p.intune_app.map(|(id, url)| view! {
                        <div class="row-actions"><button class="btn" type="button" title=url
                            on:click=move |_| open_app(id.clone())>"Open in Intune"</button></div>
                    })}
                }
                .into_any(),
                Err(e) => view! { <p class="err-text gap-above">{e}</p> }.into_any(),
            })
    }
}

/// Publish to Intune: sign-in, supersedence of the previous version, the upload and its log.
fn intune_card() -> impl IntoView {
    let c = ctx();
    let log = c.publish_log;
    let running = c.publishing;
    let status = RwSignal::new(None::<IntuneStatus>);
    let supersede = RwSignal::new("update".to_string());
    let signing_in = RwSignal::new(false);
    let load = move || {
        let Some(dir) = c.project_dir() else { return };
        spawn_local(async move {
            match api::call::<IntuneStatus>("intune_status", json!({ "project_dir": dir.clone() }))
                .await
            {
                Ok(s) if c.project_dir().as_deref() == Some(dir.as_str()) => {
                    status.try_set(Some(s));
                }
                Ok(_) => {}
                Err(e) => c.fail(e),
            }
        });
    };
    load();
    let sign_in = move |_| {
        let Some(dir) = c.project_dir() else { return };
        signing_in.set(true);
        spawn_local(async move {
            match api::call::<Option<String>>("intune_sign_in", json!({ "project_dir": dir })).await
            {
                Ok(a) => c.say(format!(
                    "Signed in to Intune as {}",
                    a.unwrap_or_else(|| "(unknown account)".into())
                )),
                Err(e) => c.note(format!("Intune sign-in: {e}")),
            }
            signing_in.set(false);
            load();
        });
    };
    let sign_out = move |_| {
        let Some(dir) = c.project_dir() else { return };
        spawn_local(async move {
            if let Err(e) = api::run("intune_sign_out", json!({ "project_dir": dir })).await {
                c.say(e);
            }
            load();
        });
    };
    let cancel = move |what: &'static str| {
        move |_| {
            spawn_local(async move {
                let _ = api::run("intune_cancel", json!({ "what": what })).await;
            });
        }
    };
    let open_app = move |id: String| {
        move |_| {
            let id = id.clone();
            spawn_local(async move {
                if let Err(e) = api::run("open_intune_app", json!({ "app_id": id })).await {
                    c.say(e);
                }
            });
        }
    };
    let publish_now = move || {
        let Some(dir) = c.project_dir() else { return };
        running.set(true);
        c.publish_timer.start();
        log.set(Vec::new());
        c.publish_target.set("intune");
        c.publish_result.set(None);
        c.intune_upload.set(None);
        c.publish_pane.set(PublishPane::Log);
        let name = c.package_name();
        let how = supersede.get_untracked();
        spawn_local(async move {
            let r = api::call::<IntuneOutcome>(
                "publish_intune",
                json!({ "project_dir": dir.clone(), "supersede": how }),
            )
            .await;
            let took = c.publish_timer.stop();
            running.set(false);
            // Another package was opened meanwhile: only the activity list hears of it.
            let here = c.project_dir().as_deref() == Some(dir.as_str());
            match r {
                Ok(o) => {
                    let text = match o.warnings.len() {
                        0 => format!("Published {name} to Intune in {took}"),
                        n => format!("Published {name} to Intune with {n} warning(s) in {took}"),
                    };
                    c.note(text.clone());
                    c.check_index();
                    if here {
                        log.update(|l| {
                            if let Some(p) = &o.superseded {
                                l.push(format!("Supersedes version {} in Intune", p.version));
                            }
                            l.push(format!("adtwrap: finished in {took}"));
                        });
                        c.published.set(true);
                        c.publish_result.set(Some(Ok(Published {
                            text,
                            warnings: o.warnings,
                            intune_app: Some((o.app_id, o.url)),
                        })));
                    }
                }
                Err(e) => {
                    c.note(format!("{name}: {e} ({took})"));
                    if here {
                        log.update(|l| {
                            l.push(format!("adtwrap: failed: {e}"));
                            l.push(format!("adtwrap: finished in {took}"));
                        });
                        c.publish_result.set(Some(Err(e)));
                    }
                }
            }
            load();
        });
    };
    // Asked first: it goes to the company's tenant, where Undo does not reach.
    let publish = move |_| {
        let sup = status.with_untracked(|s| {
            let previous = s.as_ref().and_then(|s| s.previous.clone());
            match (previous, supersede.get_untracked().as_str()) {
                (None, _) => "It supersedes nothing: no earlier version was published to Intune from adtwrap.".to_string(),
                (Some(p), "replace") => format!("It supersedes {} with Replace: Intune uninstalls {} first.", p.version, p.version),
                (Some(p), "none") => format!("It does not supersede {}.", p.version),
                (Some(p), _) => format!("It supersedes {} with Update: it installs over it.", p.version),
            }
        });
        // What adtwrap has on record may be gone from Intune since; Intune is asked, and
        // refuses the publish itself if the app is still there.
        let again = if status.with_untracked(|s| s.as_ref().is_some_and(|s| s.published.is_some()))
        {
            "This version is on record as published to Intune already. If that app is still in Intune the publish is refused and nothing is added; if it was deleted there, this adds it again.\n\n"
        } else {
            ""
        };
        c.confirm_final(
            "Publish to Intune",
            format!(
                "{again}{} is added to the company's Intune tenant as a new Win32 app, and the package is uploaded. {sup}\n\n{}",
                c.package_name(),
                open_checks(c)
            ),
            "Publish",
            publish_now,
        );
    };
    let busy = move || running.get() || signing_in.get();
    let account = move || {
        status.get().map(|s| match (s.problem, s.account) {
            (Some(problem), _) => view! {
                <p class="warn-text">{problem}</p>
                <div class="row-actions"><button class="btn" type="button" on:click=move |_| {
                    c.settings_tab.set(crate::settings::Tab::Publishing);
                    c.view.set(View::Settings);
                }>"Open Settings"</button></div>
            }.into_any(),
            (None, Some(a)) => view! {
                <dl class="kv"><dt>"Signed in"</dt><dd>{a}
                    " " <button class="linkbtn" type="button" prop:disabled=busy on:click=sign_out>"Sign out"</button></dd></dl>
            }.into_any(),
            (None, None) => view! {
                <dl class="kv"><dt>"Signed in"</dt><dd>"No; adtwrap opens the browser to sign in when you publish. "
                    <button class="linkbtn" type="button" prop:disabled=busy on:click=sign_in>
                        {move || if signing_in.get() { "Waiting for the browser…" } else { "Sign in now" }}</button>
                    {move || signing_in.get().then(|| view! { " " <button class="linkbtn" type="button" on:click=cancel("sign_in")>"Cancel"</button> })}
                </dd></dl>
            }.into_any(),
        })
    };
    let previous = move || {
        status.get().map(|s| match s.previous {
            None => view! { <p class="note">"No earlier version of this app was published to Intune from adtwrap, so this one supersedes nothing."</p> }.into_any(),
            Some(p) => view! {
                <div class="field narrow"><label>"Supersedence"</label>
                    <select aria-label="Supersedence" prop:value=move || supersede.get() prop:disabled=busy
                        on:change=move |ev| supersede.set(event_target_value(&ev))>
                        <option value="update">{format!("Update {}: install over it", p.version)}</option>
                        <option value="replace">{format!("Replace {}: Intune uninstalls it first", p.version)}</option>
                        <option value="none">"Do not supersede it"</option>
                    </select>
                    <span class="inherit">{format!("Intune app {}, as recorded for {} in published.json; adtwrap checks that it is this app in an earlier version before linking them. Update suits a package whose install removes or upgrades the earlier version itself.", p.app_id, p.version)}</span>
                </div>
            }.into_any(),
        })
    };
    // The same name and version once more is refused by Intune. The record here is only
    // what adtwrap did, though, so it is said and asked about rather than turned off: the
    // app may have been deleted in Intune since.
    let published = move || {
        status.get().and_then(|s| s.published).map(|id| view! {
            <p class="note">"This version is on record as published to Intune. Intune refuses a second app of the same name and version, whatever the revision, so publishing it again works only if that app was deleted in Intune. Otherwise package a new version."</p>
            <div class="row-actions"><button class="btn" type="button" on:click=open_app(id)>"Open in Intune"</button></div>
        })
    };
    view! {
        {account}
        {previous}
        {published}
        <div class="row-actions">
            <button class="btn primary" type="button"
                prop:disabled=move || busy() || c.read_only() || status.with(|s| s.as_ref().is_none_or(|s| s.problem.is_some()))
                on:click=publish>"Publish to Intune"</button>
            {move || (running.get() && c.publish_target.get() == "intune").then(|| view! {
                <button class="btn" type="button" on:click=cancel("publish")>"Cancel"</button>
            })}
            <span class="hint elapsed">{move || (c.publish_target.get() == "intune").then(|| c.running_for(c.publish_timer).map(|t| format!("Publishing for {t}"))).flatten()}</span>
        </div>
        {see_log("intune")}
        {result("intune")}
        <p class="note">"adtwrap checks the release against the build's manifest, packs that checked copy and uploads it, so Intune gets exactly what was built."</p>
    }
}

/// Shows `path` in Explorer.
fn show_in_explorer(c: Ctx, path: String) -> impl Fn(web_sys::MouseEvent) + Clone + 'static {
    move |_| {
        let p = path.clone();
        spawn_local(async move {
            if let Err(e) = api::run("show_in_explorer", json!({ "path": p })).await {
                c.say(e);
            }
        });
    }
}

/// The Status section of the Configuration Manager tab: the application's content and
/// deployments as the site has them, read on request and after a publish.
fn sccm_status(refresh: RwSignal<u64>) -> impl IntoView {
    use crate::dto::SccmStatus;
    let c = ctx();
    let status = RwSignal::new(None::<Result<SccmStatus, String>>);
    let reading = RwSignal::new(false);
    let read = move || {
        let Some(dir) = c.project_dir() else { return };
        reading.set(true);
        spawn_local(async move {
            let r =
                api::call::<SccmStatus>("sccm_status", json!({ "project_dir": dir.clone() })).await;
            reading.try_set(false);
            if c.project_dir().as_deref() == Some(dir.as_str()) {
                status.try_set(Some(r));
            }
        });
    };
    // A publish that made the application bumps `refresh`; the first run reads nothing.
    Effect::new(move |seen: Option<u64>| {
        let n = refresh.get();
        if seen.is_some_and(|s| s != n) {
            read();
        }
        n
    });
    let count = |n: i64, of: i64| {
        if of > 0 {
            format!("{n} of {of}")
        } else {
            n.to_string()
        }
    };
    let body = move || {
        status.get().map(|r| match r {
            Err(e) => view! { <p class="field-error" role="alert">{e}</p> }.into_any(),
            Ok(s) if !s.found => view! { <p class="note">"Not in the site: no application of the package's name."</p> }.into_any(),
            Ok(s) => {
                let content = match s.content {
                    None => view! { <tr><td>"Content"</td><td colspan="4">"Not distributed to any distribution point yet."</td></tr> }.into_any(),
                    Some(x) => view! {
                        <tr>
                            <td>"Content"</td>
                            <td class:ok={x.targeted > 0 && x.success == x.targeted}>{count(x.success, x.targeted)}" distribution points"</td>
                            <td>{x.in_progress}</td>
                            <td class:err-text={x.errors > 0}>{x.errors}</td>
                            <td>{x.unknown}</td>
                        </tr>
                    }.into_any(),
                };
                let deployments = s.deployments.into_iter().map(|d| {
                    let what = format!("{} to {}", if d.required { "Required" } else { "Available" }, d.collection);
                    if d.summarized {
                        view! {
                            <tr>
                                <td>{what}</td>
                                <td class:ok={d.targeted > 0 && d.success == d.targeted}>{format!("{} installed", count(d.success, d.targeted))}</td>
                                <td>{d.in_progress}</td>
                                <td class:err-text={d.errors > 0}>{d.errors}</td>
                                <td>{d.unknown + d.other}</td>
                            </tr>
                        }.into_any()
                    } else {
                        view! { <tr><td>{what}</td><td colspan="4">"Not summarized by the site yet: the counts come once clients report."</td></tr> }.into_any()
                    }
                }).collect_view();
                view! {
                    <div class="tablewrap"><table class="list">
                        <thead><tr><th>""</th><th>"Done"</th><th>"In progress"</th><th>"Errors"</th><th>"Unknown"</th></tr></thead>
                        <tbody>{content}{deployments}</tbody>
                    </table></div>
                }.into_any()
            }
        })
    };
    view! {
        <section class="group">
            <h3>"Status"</h3>
            <p class="note gap-below">"The application as the site has it: the content on the distribution points and each deployment, as the console counts them."</p>
            {body}
            <div class="row-actions">
                <button class="btn small" type="button" prop:disabled=move || reading.get() on:click=move |_| read()>
                    {move || if reading.get() { "Reading…" } else { "Refresh status" }}</button>
            </div>
        </section>
    }
}

/// What the tab of the deployment tool `tool` is called.
pub fn tool_title(tool: &str) -> &'static str {
    match tool {
        "sccm" => "Configuration Manager",
        "intune" => "Intune",
        _ => "Workspace ONE",
    }
}

/// The Configuration Manager tab: what the package gives the application, then the
/// publish with the choices made for it alone.
fn sccm_tab() -> impl IntoView {
    let c = ctx();
    let info = c.release;
    let log = c.publish_log;
    let running = c.publishing;
    // The console folder: the company's for the package until the packager picks another.
    let folder = RwSignal::new(String::new());
    let folder_touched = RwSignal::new(false);
    Effect::new(move |_| {
        let default = info.with(|i| i.as_ref().and_then(|i| i.sccm_folder.clone()));
        if !folder_touched.get_untracked() {
            folder.set(default.unwrap_or_default());
        }
    });
    let folders = RwSignal::new(Vec::<String>::new());
    let folders_note = RwSignal::new(None::<Result<String, String>>);
    let reading = RwSignal::new(false);
    let read_folders = move |_| {
        let Some(dir) = c.project_dir() else { return };
        reading.set(true);
        folders_note.set(None);
        spawn_local(async move {
            let r: Result<Vec<String>, String> =
                api::call("sccm_folders", json!({ "project_dir": dir })).await;
            reading.try_set(false);
            folders_note.try_set(Some(match r {
                Ok(list) => {
                    let text = match list.len() {
                        0 => "The site has no application folders yet.".to_string(),
                        1 => "1 folder read from the site.".to_string(),
                        n => format!("{n} folders read from the site."),
                    };
                    folders.try_set(list);
                    Ok(text)
                }
                Err(e) => Err(e),
            }));
        });
    };
    // The distribution point groups: the company's, ticked, until the packager changes them;
    // the site's others, read on request, unticked.
    let groups = RwSignal::new(Vec::<(String, bool)>::new());
    let groups_touched = RwSignal::new(false);
    Effect::new(move |_| {
        let company = info.with(|i| {
            i.as_ref()
                .map(|i| i.sccm_dp_groups.clone())
                .unwrap_or_default()
        });
        if groups_touched.get_untracked() {
            return;
        }
        groups.update(|list| {
            let read: Vec<(String, bool)> = list
                .iter()
                .filter(|(g, _)| !company.contains(g))
                .map(|(g, _)| (g.clone(), false))
                .collect();
            *list = company.into_iter().map(|g| (g, true)).chain(read).collect();
        });
    });
    let groups_note = RwSignal::new(None::<Result<String, String>>);
    let reading_groups = RwSignal::new(false);
    let read_groups = move |_| {
        let Some(dir) = c.project_dir() else { return };
        reading_groups.set(true);
        groups_note.set(None);
        spawn_local(async move {
            let r: Result<Vec<String>, String> =
                api::call("sccm_dp_groups", json!({ "project_dir": dir })).await;
            reading_groups.try_set(false);
            groups_note.try_set(Some(r.map(|read| {
                let text = match read.len() {
                    0 => "The site has no distribution point groups.".to_string(),
                    1 => "1 distribution point group read from the site.".to_string(),
                    n => format!("{n} distribution point groups read from the site."),
                };
                groups.update(|list| {
                    for g in read {
                        if !list.iter().any(|(x, _)| *x == g) {
                            list.push((g, false));
                        }
                    }
                });
                text
            })));
        });
    };
    let chosen = move || {
        groups.with(|l| {
            l.iter()
                .filter(|(_, on)| *on)
                .map(|(g, _)| g.clone())
                .collect::<Vec<_>>()
        })
    };
    let group_names = move || groups.with(|l| l.iter().map(|(g, _)| g.clone()).collect::<Vec<_>>());
    let group_row = move |g: String| {
        let (a, b) = (g.clone(), g.clone());
        view! {
            <label class="toggle">
                <input type="checkbox" prop:disabled=move || running.get()
                    prop:checked=move || groups.with(|l| l.iter().any(|(x, on)| *x == a && *on))
                    on:change=move |ev| {
                        let on = event_target_checked(&ev);
                        groups_touched.set(true);
                        groups.update(|l| if let Some(x) = l.iter_mut().find(|(x, _)| *x == b) { x.1 = on });
                    } />
                <span>{g}</span>
            </label>
        }
    };
    // The package's deployments, each as the question before a publish names it.
    let deployments = move || {
        c.project.with(|p| {
            p.as_ref()
                .map(|p| {
                    p.configmgr
                        .deployments
                        .iter()
                        .filter(|d| !d.collection.trim().is_empty())
                        .map(|d| match d.purpose {
                            adtwrap_types::CmPurpose::Available => {
                                format!("Available to {}", d.collection.trim())
                            }
                            adtwrap_types::CmPurpose::Required => format!(
                                "REQUIRED to {}, deadline {}",
                                d.collection.trim(),
                                match d.deadline_days.unwrap_or(0) {
                                    0 => "as soon as possible".to_string(),
                                    n => format!("in {n} day(s)"),
                                }
                            ),
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    };
    let deploy = RwSignal::new(true);
    // Bumped when a publish made the application, so Status reads it.
    let published = RwSignal::new(0u64);
    let sccm = move |what_if: bool| {
        let Some(dir) = c.project_dir() else { return };
        running.set(true);
        c.publish_timer.start();
        log.set(Vec::new());
        c.publish_target.set("sccm");
        c.publish_result.set(None);
        c.publish_pane.set(PublishPane::Log);
        let name = c.package_name();
        let folder = folder.get_untracked().trim().to_string();
        let dp_groups = untrack(chosen);
        let no_deployment = !deploy.get_untracked();
        spawn_local(async move {
            let r = api::run(
                "publish_sccm",
                json!({ "project_dir": dir.clone(), "what_if": what_if, "folder": folder, "dp_groups": dp_groups, "no_deployment": no_deployment }),
            )
            .await;
            let took = c.publish_timer.stop();
            running.set(false);
            // Another package was opened meanwhile: only the activity list hears of it.
            let here = c.project_dir().as_deref() == Some(dir.as_str());
            let done = match r {
                Ok(()) if what_if => {
                    c.say(format!("Dry run finished in {took}"));
                    c.log(format!(
                        "{name}: dry run of the Configuration Manager publish ({took})"
                    ));
                    Ok(format!(
                        "Dry run finished in {took}: the log says what the publish would do."
                    ))
                }
                Ok(()) => {
                    let text = format!("Published {name} to Configuration Manager in {took}");
                    c.note(text.clone());
                    // The package tree shows it as published.
                    c.check_index();
                    if here {
                        c.published.set(true);
                        published.update(|n| *n += 1);
                    }
                    Ok(text)
                }
                Err(e) => {
                    c.note(format!("{name}: {e} ({took})"));
                    Err(e)
                }
            };
            if here {
                log.update(|l| {
                    if let Err(e) = &done {
                        l.push(format!("adtwrap: failed: {e}"));
                    }
                    l.push(format!("adtwrap: finished in {took}"));
                });
                c.publish_result.set(Some(done.map(|text| Published {
                    text,
                    warnings: Vec::new(),
                    intune_app: None,
                })));
            }
        });
    };
    // Asked first: it creates the application and distributes it, where Undo does not reach.
    let sccm_publish = move || {
        let distribution = match untrack(chosen).as_slice() {
            [] => "It distributes the content to no distribution point group.".to_string(),
            g => format!("It distributes the content to {}.", g.join(", ")),
        };
        let deployed = match untrack(deployments) {
            list if list.is_empty() => String::new(),
            _ if !deploy.get_untracked() => {
                " It deploys it nowhere: Create the deployments is off.".to_string()
            }
            list => format!(" Then it deploys it:\n• {}", list.join("\n• ")),
        };
        c.confirm_final(
            "Publish to Configuration Manager",
            format!(
                "Publish-SCCM.ps1 copies {} to the company's content share and creates the application with its deployment type and detection script. {distribution}{deployed}\n\n{}",
                c.package_name(),
                open_checks(c)
            ),
            "Publish",
            move || sccm(false),
        );
    };
    let publish = move || {
        info.get().map(|i| match i.sccm_script.clone() {
            None => view! { <p class="note">"Build the package to create Release\\SCCM\\Publish-SCCM.ps1."</p> }.into_any(),
            Some(script) => view! {
                <p class="note gap-below">"Publish-SCCM.ps1 copies the content to the company's content share, creates the application with a PSADT deployment type and the detection script, and distributes it. What is chosen here is for this publish only."</p>
                {(!i.console).then(|| view! { <p class="warn-text">"The Configuration Manager console is not installed on this machine; run the script where it is."</p> })}
                <div class="field wide"><label for="cm-folder">"Console folder"</label>
                    <div class="row-actions">
                        <input id="cm-folder" type="text" placeholder="Applications root"
                            prop:value=move || folder.get()
                            prop:disabled=move || running.get()
                            on:input=move |ev| { folder_touched.set(true); folder.set(event_target_value(&ev)); } />
                        // Every folder of the site, whatever the field holds; picking one fills the field.
                        {move || (!folders.with(Vec::is_empty)).then(|| view! {
                            <select aria-label="Folders of the site" prop:disabled=move || running.get()
                                prop:value=move || {
                                    let f = folder.get();
                                    if f.trim().is_empty() { "\u{0}root".to_string() }
                                    else if folders.with(|l| l.contains(&f)) { f }
                                    else { String::new() }
                                }
                                on:change=move |ev| {
                                    let v = event_target_value(&ev);
                                    if v.is_empty() { return; }
                                    folder_touched.set(true);
                                    folder.set(if v == "\u{0}root" { String::new() } else { v });
                                }>
                                <option value="" disabled=true>"Pick a folder…"</option>
                                <option value="\u{0}root">"(Applications root)"</option>
                                {folders.get().into_iter().map(|f| view! { <option value=f.clone()>{f.clone()}</option> }).collect_view()}
                            </select>
                        })}
                        <button class="btn" type="button" title="Reads the folders under Software Library > Applications from the site"
                            prop:disabled=move || reading.get() || running.get() on:click=read_folders>
                            {move || if reading.get() { "Reading…" } else { "Read folders" }}</button>
                    </div>
                    {move || folders_note.get().map(|r| match r {
                        Ok(t) => view! { <span class="inherit">{t}</span> }.into_any(),
                        Err(e) => view! { <span class="field-error" role="alert">{e}</span> }.into_any(),
                    })}
                    <span class="inherit">"Under Software Library › Applications. Pick one of the site's folders after Read folders, or type a path; a new application lands in the root and is moved here after it is made, and missing folders are made. Empty leaves it in the root."</span>
                </div>
                <div class="field wide mt-10"><label>"Distribution point groups"</label>
                    <div class="toggles">
                        <For each=group_names key=|g| g.clone() children=group_row />
                    </div>
                    <div class="row-actions">
                        <button class="btn small" type="button" title="Reads the distribution point groups of the site"
                            prop:disabled=move || reading_groups.get() || running.get() on:click=read_groups>
                            {move || if reading_groups.get() { "Reading…" } else { "Read DP groups" }}</button>
                    </div>
                    {move || groups_note.get().map(|r| match r {
                        Ok(t) => view! { <span class="inherit">{t}</span> }.into_any(),
                        Err(e) => view! { <span class="field-error" role="alert">{e}</span> }.into_any(),
                    })}
                    {move || chosen().is_empty().then(|| view! { <span class="warn-text">"None ticked: the content is not distributed; distribute it in the console."</span> })}
                    <span class="inherit">"The company's groups are ticked; Read DP groups adds the site's others."</span>
                </div>
                {move || (!deployments().is_empty()).then(|| view! {
                    <div class="toggles mt-10">
                        <label class="toggle">
                            <input type="checkbox" prop:checked=move || deploy.get() prop:disabled=move || running.get()
                                on:change=move |ev| deploy.set(event_target_checked(&ev)) />
                            <span>"Create the deployments"<small>{move || format!("{}. Off makes the application without them (-NoDeployment).", deployments().join("; "))}</small></span>
                        </label>
                    </div>
                })}
                <div class="row-actions">
                    <button class="btn" type="button" prop:disabled=move || running.get() || !i.console on:click=move |_| sccm(true)>"Dry run (WhatIf)"</button>
                    <button class="btn primary" type="button" prop:disabled=move || running.get() || !i.console || c.read_only() on:click=move |_| sccm_publish()>"Publish to Configuration Manager"</button>
                    <button class="btn" type="button" title="Shows Publish-SCCM.ps1 in Explorer" on:click=show_in_explorer(c, script)>"Show in Explorer"</button>
                    {move || (running.get() && c.publish_target.get() == "sccm").then(|| view! {
                        <button class="btn" type="button" title="Stops Publish-SCCM.ps1; what it did so far stays in Configuration Manager"
                            on:click=move |_| spawn_local(async move { let _ = api::run("cancel_run", json!({ "what": "sccm" })).await; })>"Cancel"</button>
                    })}
                    <span class="hint elapsed">{move || (c.publish_target.get() == "sccm").then(|| c.running_for(c.publish_timer).map(|t| format!("Publishing for {t}"))).flatten()}</span>
                </div>
            }.into_any(),
        })
    };
    view! {
        {crate::delivery::configmgr_deployment_type()}
        {crate::delivery::configmgr_supersedence()}
        {crate::delivery::configmgr_deployments()}
        <section class="group">
            <h3>"Publish"</h3>
            {publish}
            {see_log("sccm")}
            {result("sccm")}
        </section>
        {sccm_status(published)}
    }
}

/// The Intune tab: what Intune gets with the app, the upload, and the values for adding it
/// by hand.
fn intune_tab() -> impl IntoView {
    let c = ctx();
    let info = c.release;
    // None while the release is not read yet; Some(false) when it has no .intunewin.
    let built = Memo::new(move |_| info.with(|i| i.as_ref().map(|i| i.intunewin)));
    view! {
        {crate::delivery::package_section()}
        <section class="group">
            <h3>"Publish"</h3>
            // Keyed on whether there is one: a new reading of the release must not rebuild the
            // card, which would ask Intune again and forget the supersedence chosen.
            {move || built.get().map(|b| if b {
                intune_card().into_any()
            } else {
                view! { <p class="note">"Build the package to publish it to Intune."</p> }.into_any()
            })}
        </section>
        {move || (built.get() == Some(true)).then(intune_by_hand)}
    }
}

/// Makes the files for adding the app by hand in the admin center from a checked copy of
/// the build. The .intunewin on the share is not pointed to: anyone who can write there can
/// change it.
fn intune_by_hand() -> impl IntoView {
    use crate::dto::IntuneUpload;
    let c = ctx();
    let info = c.release;
    let made = RwSignal::new(None::<Result<IntuneUpload, String>>);
    let making = RwSignal::new(false);
    // Another package, or a new build: the files made are not of it.
    Effect::new(move |_| {
        info.track();
        made.set(None);
    });
    let make = move |_| {
        let Some(dir) = c.project_dir() else { return };
        making.set(true);
        made.set(None);
        spawn_local(async move {
            let r =
                api::call::<IntuneUpload>("intune_upload", json!({ "project_dir": dir.clone() }))
                    .await;
            making.try_set(false);
            if c.project_dir().as_deref() == Some(dir.as_str()) {
                made.try_set(Some(r));
            }
        });
    };
    view! {
        <section class="group">
            <h3>"Add it by hand"</h3>
            <p class="note">"Checks the build, and the approval when the company requires one, and makes the .intunewin file and the detection script in a folder of your own. Upload those two in the admin center, not the ones in the package's Release folder. Preview, beside the step, shows every value to copy, page by page."</p>
            <div class="row-actions"><button class="btn" type="button" prop:disabled=move || making.get() on:click=make>
                {move || if making.get() { "Checking…" } else { "Make upload files" }}</button></div>
            {move || made.get().map(|r| match r {
                Ok(f) => view! {
                    <dl class="kv">
                        <dt>"Package"</dt><dd class="mono">{f.intunewin}</dd>
                        <dt>"Detection"</dt><dd class="mono">{f.detect_script}</dd>
                    </dl>
                }.into_any(),
                Err(e) => view! { <p class="err-text" role="alert">{e}</p> }.into_any(),
            })}
        </section>
    }
}

/// The Workspace ONE tab: makes the files to upload in the UEM console from a checked copy
/// of the build. The ones on the share are not pointed to: anyone who can write there can
/// change them.
fn workspaceone_tab() -> impl IntoView {
    use crate::dto::Ws1Upload;
    let c = ctx();
    let info = c.release;
    let made = RwSignal::new(None::<Result<Ws1Upload, String>>);
    let making = RwSignal::new(false);
    // Another package, or a new build: the files made are not of it.
    Effect::new(move |_| {
        info.track();
        made.set(None);
    });
    let make = move |_| {
        let Some(dir) = c.project_dir() else { return };
        making.set(true);
        made.set(None);
        spawn_local(async move {
            let r =
                api::call::<Ws1Upload>("ws1_upload", json!({ "project_dir": dir.clone() })).await;
            making.try_set(false);
            if c.project_dir().as_deref() == Some(dir.as_str()) {
                made.try_set(Some(r));
            }
        });
    };
    view! {
        <section class="group">
            <h3>"Upload"</h3>
            {move || info.get().map(|i| match i.workspaceone.clone() {
                None => view! { <p class="note">"Build the package first; the zip and the detection script to upload are made from the build."</p> }.into_any(),
                Some(w) => view! {
                    {(!w.detect_current).then(|| view! {
                        <p class="err-text">"This detection script is not the one adtwrap generates for the package: it was changed after the build, or the package changed since. The UEM console runs it as SYSTEM on every client, so build the package again before uploading it."</p>
                    })}
                    <p class="note">"Checks the build, and the approval when the company requires one, and makes the zip and the detection script in a folder of your own. Upload those two in the UEM console as a Windows app, not the ones in the package's Release folder. The Workspace ONE section of README-DEPLOY.md lists the commands and settings to enter."</p>
                    <div class="row-actions"><button class="btn primary" type="button" prop:disabled=move || making.get() on:click=make>
                        {move || if making.get() { "Checking…" } else { "Make upload files" }}</button></div>
                }.into_any(),
            })}
            {move || made.get().map(|r| match r {
                Ok(f) => view! {
                    <dl class="kv">
                        <dt>"Package"</dt><dd class="mono">{f.zip}</dd>
                        <dt>"Detection"</dt><dd class="mono">{f.detect_script}</dd>
                    </dl>
                }.into_any(),
                Err(e) => view! { <p class="err-text" role="alert">{e}</p> }.into_any(),
            })}
        </section>
    }
}

/// A tab per deployment tool in use, each panel built once and kept while its tool stays
/// in use, so what was read or chosen in it stays when another tab is looked at. A tool
/// not in use gets neither tab nor panel.
fn tool_tabs() -> impl IntoView {
    let c = ctx();
    let tools = Memo::new(move |_| c.tools());
    // The tab chosen, or the first tool in use when that tool is not.
    let shown = Memo::new(move |_| {
        let chosen = c.publish_tab.get();
        tools.with(|t| {
            if t.contains(&chosen) {
                chosen
            } else {
                t.first().copied().unwrap_or("sccm")
            }
        })
    });
    let tab = move |t: &'static str| {
        view! {
            <button type="button" role="tab" id=format!("publish-tab-{t}") aria-controls=format!("publish-panel-{t}")
                tabindex=move || if shown.get() == t { "0" } else { "-1" }
                aria-selected=move || (shown.get() == t).to_string()
                on:click=move |_| c.publish_tab.set(t)>
                {tool_title(t)}
                {move || (c.publishing.get() && c.publish_target.get() == t).then(|| view! {
                    <span class="dot warn" title="Publishing" aria-label="publishing">" ●"</span>
                })}
            </button>
        }
    };
    let panel = move |t: &'static str| {
        let body = match t {
            "sccm" => sccm_tab().into_any(),
            "intune" => intune_tab().into_any(),
            _ => workspaceone_tab().into_any(),
        };
        view! {
            <div role="tabpanel" id=format!("publish-panel-{t}") aria-labelledby=format!("publish-tab-{t}")
                data-tool=t prop:hidden=move || shown.get() != t>{body}</div>
        }
    };
    view! {
        <Show when=move || !tools.with(Vec::is_empty)>
            <div class="tool-tabs" role="tablist" aria-label="Deployment tools" on:keydown=move |ev| menu::tab_keys(&ev)>
                <For each=move || tools.get() key=|t| *t children=tab />
            </div>
            <For each=move || tools.get() key=|t| *t children=panel />
        </Show>
    }
}

pub fn view() -> impl IntoView {
    let c = ctx();
    c.span.set(None);
    c.load_release(false);
    view! {
        {head("Publish", "Hand the built package to the deployment tools. Build first; publishing uses what is in Release\\.")}
        {checklist()}
        {approval()}
        {crate::delivery::shared_section()}
        {tool_tabs()}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_alone_is_no_notes() {
        let template = "## Overview\n\n\n## Prerequisites\n\n\n## Handover to next version\n\n";
        assert!(!notes_written(template));
        assert!(!notes_written(""));
        assert!(notes_written(&format!(
            "{template}Ask J. Berg about the licence key.\n"
        )));
    }
}
