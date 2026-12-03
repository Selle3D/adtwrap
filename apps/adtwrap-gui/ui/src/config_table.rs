//! A `config.psd1` table: section, key and value rows, with the toolkit's own keys offered
//! as a key is typed. Used for a template's values and a package's overrides.

use std::collections::BTreeMap;

use adtwrap_types::ParamValue;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::json;

use crate::api;
use crate::steps::{CONFIG_SECTIONS, config_shown, config_typed};

pub type Config = BTreeMap<String, BTreeMap<String, ParamValue>>;

/// A key of the toolkit's `config.psd1` (`config_keys`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct KeyInfo {
    pub section: String,
    pub key: String,
    pub value: String,
    pub comment: String,
}

/// The table. `set` gets `None` to remove a key; `prefix` is put before each row's
/// `data-key` (`config.Toolkit.LogPath`) so problems can point at it, or `None`.
pub fn config_table(
    entries: Signal<Config>,
    set: impl Fn(String, String, Option<ParamValue>) + Copy + Send + Sync + 'static,
    read_only: Signal<bool>,
    prefix: Option<&'static str>,
    empty: &'static str,
) -> impl IntoView {
    let known = RwSignal::new(Vec::<KeyInfo>::new());
    spawn_local(async move {
        if let Ok(k) = api::call::<Vec<KeyInfo>>("config_keys", json!({})).await {
            known.try_set(k);
        }
    });
    let info = move |s: &str, k: &str| {
        known.with(|list| {
            list.iter()
                .find(|i| i.section == s && i.key.eq_ignore_ascii_case(k))
                .cloned()
        })
    };
    let rows = move || {
        entries.with(|c| {
            c.iter()
                .flat_map(|(s, m)| m.keys().map(move |k| (s.clone(), k.clone())))
                .collect::<Vec<_>>()
        })
    };
    let row = move |(section, key): (String, String)| {
        let (s1, k1) = (section.clone(), key.clone());
        let (s2, k2) = (section.clone(), key.clone());
        let (s3, k3) = (section.clone(), key.clone());
        let remove_label = format!("Remove {key}");
        let about = info(&section, &key);
        let title = about
            .as_ref()
            .map(|i| format!("{} The toolkit's own value: {}", i.comment, i.value))
            .unwrap_or_else(|| "Not a key of the toolkit's config.psd1".into());
        let unknown = about.is_none() && known.with_untracked(|k| !k.is_empty());
        let data_key = prefix.map(|p| format!("{p}.{section}.{key}"));
        view! {
            <tr data-key=data_key>
                <td class="mono">{section}</td>
                <td class="mono" title=title>{key}{unknown.then(|| view! { " " <span class="badge warn">"unknown"</span> })}</td>
                <td><input type="text" class="mono" style="width:100%" aria-label="Value"
                    prop:value=move || entries.with(|c| c.get(&s1).and_then(|m| m.get(&k1)).map(config_shown).unwrap_or_default())
                    prop:readOnly=move || read_only.get()
                    on:change=move |ev| set(s2.clone(), k2.clone(), Some(config_typed(&event_target_value(&ev)))) /></td>
                <td style="width:1%"><button class="x" type="button" aria-label=remove_label.clone() title=remove_label prop:disabled=move || read_only.get()
                    on:click=move |_| set(s3.clone(), k3.clone(), None)>"✕"</button></td>
            </tr>
        }
    };
    let new_section = RwSignal::new("Toolkit".to_string());
    let new_key = RwSignal::new(String::new());
    let add = move || {
        let s = new_section.get_untracked();
        let typed = new_key.get_untracked().trim().to_string();
        if typed.is_empty() {
            return;
        }
        // The toolkit's spelling, and its value to start from.
        let (k, v) = match info(&s, &typed) {
            Some(i) => (i.key, config_typed(i.value.trim_matches('\''))),
            None => (typed, ParamValue::String(String::new())),
        };
        set(s, k, Some(v));
        new_key.set(String::new());
    };
    let hint = move || {
        let k = new_key.get();
        (!k.trim().is_empty())
            .then(|| info(&new_section.get(), k.trim()))
            .flatten()
            .map(|i| format!("{} Toolkit's value: {}", i.comment, i.value))
    };
    let list_id = format!("cfg-keys-{}", prefix.unwrap_or("t"));
    let list_id2 = list_id.clone();
    view! {
        <div class="tablewrap"><table class="list">
            <thead><tr><th>"Section"</th><th>"Key"</th><th>"Value"</th><th></th></tr></thead>
            <tbody><For each=rows key=|k| k.clone() children=row /></tbody>
        </table></div>
        <Show when=move || rows().is_empty()>
            <p class="note">{empty}</p>
        </Show>
        <div class="row-actions">
            <select aria-label="Section" prop:disabled=move || read_only.get() on:change=move |ev| new_section.set(event_target_value(&ev))>
                {CONFIG_SECTIONS.iter().map(|s| view! { <option value=*s selected=move || new_section.get() == *s>{*s}</option> }).collect_view()}
            </select>
            <input type="text" class="mono" placeholder="Key, e.g. LogPath" aria-label="Key" list=list_id
                prop:disabled=move || read_only.get() prop:value=new_key
                on:input=move |ev| new_key.set(event_target_value(&ev))
                on:keydown=move |ev| if ev.key() == "Enter" { add() } />
            <datalist id=list_id2>
                {move || known.with(|k| k.iter().filter(|i| i.section == new_section.get()).map(|i| {
                    view! { <option value=i.key.clone()>{i.comment.clone()}</option> }
                }).collect_view())}
            </datalist>
            <button class="btn small" type="button" prop:disabled=move || read_only.get() on:click=move |_| add()>"+ Key"</button>
        </div>
        {move || hint().map(|h| view! { <p class="hint" style="margin:4px 0 0">{h}</p> })}
        <p class="note">"Type $true or $false for switches; whole numbers stay numbers. Hover a key for what it does."</p>
    }
}

/// `config` with `key` of `section` set, or removed when `value` is `None`.
pub fn with_key(config: &mut Config, section: String, key: String, value: Option<ParamValue>) {
    match value {
        Some(v) => {
            config.entry(section).or_default().insert(key, v);
        }
        None => {
            if let Some(m) = config.get_mut(&section) {
                m.remove(&key);
                if m.is_empty() {
                    config.remove(&section);
                }
            }
        }
    }
}
