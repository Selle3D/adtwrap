//! 6 Behaviour (what the user sees), and the `config.psd1` value helpers the config tables use.

use adtwrap_types::{ParamValue, ProcessToClose, WelcomeCountdown};
use leptos::prelude::*;

use super::{diagnostics, head};
use crate::state::{Step, ctx};
use crate::widgets::*;

/// What the countdown does when it runs out, in the dialog's words.
const COUNTDOWN: &[(&str, &str)] = &[
    ("close-apps", "Close apps when deferral is over"),
    ("close-apps-always", "Close apps, deferral or not"),
    ("continue", "Go on installing, deferral or not"),
];

pub fn behaviour() -> impl IntoView {
    let c = ctx();
    c.span.set(Some("behaviour".into()));
    let rows = move || {
        c.project.with(|p| {
            p.as_ref()
                .map_or(0, |p| p.behaviour.processes_to_close.len())
        })
    };
    let proc_get = move |i: usize| {
        c.project.with(|p| {
            p.as_ref()
                .and_then(|p| p.behaviour.processes_to_close.get(i))
                .map(|x| {
                    (
                        x.name().to_string(),
                        x.description().unwrap_or_default().to_string(),
                    )
                })
                .unwrap_or_default()
        })
    };
    let proc_set = move |i: usize, name: Option<String>, desc: Option<String>| {
        c.edit_at(format!("behaviour.processes_to_close[{i}]"), |p| {
            if let Some(x) = p.behaviour.processes_to_close.get_mut(i) {
                let n = name.unwrap_or_else(|| x.name().to_string());
                let d = desc.unwrap_or_else(|| x.description().unwrap_or_default().to_string());
                *x = if d.trim().is_empty() {
                    ProcessToClose::Name(n)
                } else {
                    ProcessToClose::Described {
                        name: n,
                        description: d,
                    }
                };
            }
        });
    };
    let proc_row = move |i: usize| {
        view! {
            <tr data-key=format!("behaviour.processes_to_close[{i}]")>
                <td><input type="text" class="mono" aria-label="Process name" style="width:100%"
                    prop:value=move || proc_get(i).0 prop:readOnly=move || c.read_only()
                    on:input=move |ev| proc_set(i, Some(event_target_value(&ev)), None) /></td>
                <td><input type="text" aria-label="Shown as" style="width:100%"
                    prop:value=move || proc_get(i).1 prop:readOnly=move || c.read_only()
                    on:input=move |ev| proc_set(i, None, Some(event_target_value(&ev))) /></td>
                <td><button class="x" type="button" aria-label="Remove this process" title="Remove this process" prop:disabled=move || c.read_only()
                    on:click=move |_| c.remove("Process removed", |p| { if i < p.behaviour.processes_to_close.len() { p.behaviour.processes_to_close.remove(i); } })>"✕"</button></td>
            </tr>
        }
    };
    view! {
        {head("Behaviour", "The welcome dialog, deferral, progress and the end of the run. Silent deployments skip the dialogs.")}
        {diagnostics(Step::Behaviour)}
        <section class="group">
            <h3>"Welcome and closing apps"</h3>
            <div class="toggles">
                {toggle("Show the welcome dialog", "behaviour.show_welcome", "Ask before installing; close apps in the list below.", |p| p.behaviour.show_welcome, |p, v| p.behaviour.show_welcome = v)}
                {toggle("Allow deferral", "behaviour.allow_defer", "Let the user postpone.", |p| p.behaviour.allow_defer, |p, v| p.behaviour.allow_defer = v)}
                {toggle("Keep the prompt on top", "behaviour.persist_prompt", "PersistPrompt.", |p| p.behaviour.persist_prompt, |p, v| p.behaviour.persist_prompt = v)}
                {toggle("Check disk space", "behaviour.check_disk_space", "Stop when there is not enough room.", |p| p.behaviour.check_disk_space, |p, v| p.behaviour.check_disk_space = v)}
                {toggle("Wait for a pending restart", "behaviour.block_on_pending_reboot", "Don't install while Windows waits for a restart; exit code 1618 has Intune and Configuration Manager try again later.", |p| p.behaviour.block_on_pending_reboot, |p, v| p.behaviour.block_on_pending_reboot = v)}
                {toggle("Minimise other windows", "behaviour.minimize_windows", "", |p| p.behaviour.minimize_windows, |p, v| p.behaviour.minimize_windows = v)}
                {toggle("Block the apps while installing", "behaviour.block_execution", "BlockExecution.", |p| p.behaviour.block_execution, |p, v| p.behaviour.block_execution = v)}
                {toggle("Defer only while the apps run", "behaviour.defer_only_when_running", "No deferral when none of the apps to close is open.", |p| p.behaviour.defer_only_when_running, |p, v| p.behaviour.defer_only_when_running = v)}
                {toggle("Ask to save documents", "behaviour.prompt_to_save", "Before the apps close. Only for a user, not in the system context.", |p| p.behaviour.prompt_to_save, |p, v| p.behaviour.prompt_to_save = v)}
            </div>
            <div class="grid mt-12">
                {number("Deferrals allowed", "behaviour.defer_times", |p| p.behaviour.defer_times, |p, v| p.behaviour.defer_times = v)}
                {number_opt("Defer for at most (days)", "behaviour.defer_days", |p| p.behaviour.defer_days, |p, v| p.behaviour.defer_days = v)}
                {text_opt("Defer until (yyyy-MM-dd)", "behaviour.defer_deadline", |p| p.behaviour.defer_deadline.clone(), |p, v| p.behaviour.defer_deadline = v)}
                {number_opt("Ask again after deferral (minutes)", "behaviour.defer_run_interval_minutes", |p| p.behaviour.defer_run_interval_minutes, |p, v| p.behaviour.defer_run_interval_minutes = v)}
                {number("Countdown (s)", "behaviour.close_countdown", |p| p.behaviour.close_countdown, |p, v| p.behaviour.close_countdown = v)}
                {select("When the countdown runs out", "behaviour.countdown", COUNTDOWN,
                    |p| tag(&p.behaviour.countdown.unwrap_or_default()),
                    |p, v| p.behaviour.countdown = untag::<WelcomeCountdown>(&v).filter(|x| *x != WelcomeCountdown::CloseApps))}
                {number_opt("Disk space needed (MB)", "behaviour.required_disk_mb", |p| p.behaviour.required_disk_mb, |p, v| p.behaviour.required_disk_mb = v)}
                {area_opt("Custom message in the dialog", "behaviour.custom_message", |p| p.behaviour.custom_message.clone(), |p, v| p.behaviour.custom_message = v)}
            </div>
            <p class="note">"A deadline, a number of days and a number of deferrals can be combined; the first one reached ends deferral. Empty disk space: what the package's files take."</p>
        </section>
        <section class="group">
            <h3>"Processes to close"</h3>
            <div class="tablewrap"><table class="list">
                <thead><tr><th>"Process"</th><th>"Shown as"</th><th></th></tr></thead>
                <tbody><For each=move || 0..rows() key=|i| *i children=proc_row /></tbody>
            </table></div>
            <div class="row-actions">
                <button class="btn small" type="button" prop:disabled=move || c.read_only()
                    on:click=move |_| c.edit_at("behaviour.processes_to_close", |p| p.behaviour.processes_to_close.push(ProcessToClose::Name(String::new())))>"+ Process"</button>
            </div>
            <p class="note">"Names without .exe, as PSADT expects them."</p>
        </section>
        <section class="group">
            <h3>"Progress and the end of the run"</h3>
            <div class="toggles">
                {toggle("Show progress", "behaviour.show_progress", "", |p| p.behaviour.show_progress, |p, v| p.behaviour.show_progress = v)}
                {toggle("Show a completion message", "behaviour.show_completion", "", |p| p.behaviour.show_completion, |p, v| p.behaviour.show_completion = v)}
                {toggle("Prompt for a restart", "behaviour.restart_prompt", "", |p| p.behaviour.restart_prompt, |p, v| p.behaviour.restart_prompt = v)}
            </div>
            <div class="grid mt-12">
                {text_opt("Completion message", "behaviour.completion_message", |p| p.behaviour.completion_message.clone(), |p, v| p.behaviour.completion_message = v)}
                {number_opt("Restart countdown (s)", "behaviour.restart_countdown", |p| p.behaviour.restart_countdown, |p, v| p.behaviour.restart_countdown = v)}
            </div>
        </section>
    }
}

/// `config.psd1` sections the toolkit has.
pub(crate) const SECTIONS: &[&str] = &["Assets", "MSI", "Toolkit", "UI"];

pub(crate) fn shown(v: &ParamValue) -> String {
    match v {
        ParamValue::Bool(b) => {
            if *b {
                "$true".into()
            } else {
                "$false".into()
            }
        }
        ParamValue::Int(n) => n.to_string(),
        ParamValue::Float(f) => f.to_string(),
        ParamValue::String(s) => s.clone(),
        ParamValue::Array(a) => a.iter().map(shown).collect::<Vec<_>>().join(", "),
    }
}

/// `$true`/`$false`, whole numbers and text, as the value is typed.
pub(crate) fn typed(s: &str) -> ParamValue {
    let t = s.trim();
    match t.to_ascii_lowercase().as_str() {
        "$true" | "true" => ParamValue::Bool(true),
        "$false" | "false" => ParamValue::Bool(false),
        _ => t.parse().map(ParamValue::Int).unwrap_or_else(|_| s.into()),
    }
}
