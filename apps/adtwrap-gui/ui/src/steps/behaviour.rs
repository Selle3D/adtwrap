//! 6 Behaviour (what the user sees) and 8 Toolkit config (`config.psd1` overrides).

use adtwrap_types::{ParamValue, ProcessToClose};
use leptos::prelude::*;

use super::{diagnostics, head};
use crate::state::{Step, ctx};
use crate::widgets::*;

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
                <td><button class="x" type="button" aria-label="Remove" prop:disabled=move || c.read_only()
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
                {toggle("Minimise other windows", "behaviour.minimize_windows", "", |p| p.behaviour.minimize_windows, |p, v| p.behaviour.minimize_windows = v)}
                {toggle("Block the apps while installing", "behaviour.block_execution", "BlockExecution.", |p| p.behaviour.block_execution, |p, v| p.behaviour.block_execution = v)}
            </div>
            <div class="grid" style="margin-top:12px">
                {number("Deferrals allowed", "behaviour.defer_times", |p| p.behaviour.defer_times, |p, v| p.behaviour.defer_times = v)}
                {number_opt("Defer for at most (days)", "behaviour.defer_days", |p| p.behaviour.defer_days, |p, v| p.behaviour.defer_days = v)}
                {number("Close-apps countdown (s)", "behaviour.close_countdown", |p| p.behaviour.close_countdown, |p, v| p.behaviour.close_countdown = v)}
                {area_opt("Custom message in the dialog", "behaviour.custom_message", |p| p.behaviour.custom_message.clone(), |p, v| p.behaviour.custom_message = v)}
            </div>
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
            <div class="grid" style="margin-top:12px">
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

pub fn configuration() -> impl IntoView {
    let c = ctx();
    c.span.set(None);
    let keys = move || {
        c.project.with(|p| {
            p.as_ref()
                .map(|p| {
                    p.config
                        .iter()
                        .flat_map(|(s, m)| m.keys().map(move |k| (s.clone(), k.clone())))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    };
    let new_section = RwSignal::new("Toolkit".to_string());
    let new_key = RwSignal::new(String::new());
    let row = move |(section, key): (String, String)| {
        let (s1, k1) = (section.clone(), key.clone());
        let (s2, k2) = (section.clone(), key.clone());
        let (s3, k3) = (section.clone(), key.clone());
        let at = format!("config.{section}.{key}");
        view! {
            <tr data-key=at>
                <td class="mono">{section}</td>
                <td class="mono">{key}</td>
                <td><input type="text" class="mono" style="width:100%" aria-label="Value"
                    prop:value=move || c.project.with(|p| p.as_ref().and_then(|p| p.config.get(&s1)?.get(&k1).map(shown)).unwrap_or_default())
                    prop:readOnly=move || c.read_only()
                    on:input=move |ev| {
                        let v = typed(&event_target_value(&ev));
                        let (s, k) = (s2.clone(), k2.clone());
                        c.edit_at(format!("config.{s}.{k}"), |p| { p.config.entry(s).or_default().insert(k, v); });
                    } /></td>
                <td><button class="x" type="button" aria-label="Remove" prop:disabled=move || c.read_only()
                    on:click=move |_| {
                        let (s, k) = (s3.clone(), k3.clone());
                        c.edit_at(format!("config.{s}.{k}"), |p| {
                            if let Some(m) = p.config.get_mut(&s) {
                                m.remove(&k);
                                if m.is_empty() { p.config.remove(&s); }
                            }
                        });
                    }>"✕"</button></td>
            </tr>
        }
    };
    let add = move |_| {
        let (s, k) = (
            new_section.get_untracked(),
            new_key.get_untracked().trim().to_string(),
        );
        if k.is_empty() {
            return;
        }
        c.edit_at(format!("config.{s}.{k}"), |p| {
            p.config
                .entry(s)
                .or_default()
                .entry(k)
                .or_insert(ParamValue::String(String::new()));
        });
        new_key.set(String::new());
    };
    view! {
        {head("Toolkit config", "Values written into Config\\config.psd1 for this package. They override the company defaults, which override the toolkit's own.")}
        {diagnostics(Step::ToolkitConfig)}
        <section class="group cfg-edit">
            <h3>"Overrides"</h3>
            <div class="tablewrap"><table class="list">
                <thead><tr><th>"Section"</th><th>"Key"</th><th>"Value"</th><th></th></tr></thead>
                <tbody><For each=keys key=|k| k.clone() children=row /></tbody>
            </table></div>
            <Show when=move || keys().is_empty()>
                <p class="note">"No overrides: the package uses the company defaults (CompanyName, accent colour, branding) and the toolkit's own values."</p>
            </Show>
            <div class="row-actions">
                <select aria-label="Section" prop:disabled=move || c.read_only() on:change=move |ev| new_section.set(event_target_value(&ev))>
                    {SECTIONS.iter().map(|s| view! { <option value=*s selected=*s == "Toolkit">{*s}</option> }).collect_view()}
                </select>
                <input type="text" class="mono" placeholder="Key, e.g. LogPath" aria-label="Key"
                    prop:disabled=move || c.read_only() prop:value=new_key on:input=move |ev| new_key.set(event_target_value(&ev)) />
                <button class="btn small" type="button" prop:disabled=move || c.read_only() on:click=add>"+ Override"</button>
            </div>
            <p class="note">"Type $true or $false for switches; whole numbers stay numbers."</p>
        </section>
    }
}
