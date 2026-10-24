//! Form fields bound to the open project. Each takes the field's key (as `validate.rs`
//! names it, e.g. `app.vendor`), a getter and a setter over [`Project`]; editing goes
//! through [`Ctx::edit_at`], which saves, refreshes the preview and marks the field's lines.

use adtwrap_types::Project;
use leptos::prelude::*;

use crate::state::ctx;

pub fn opt(s: String) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| s.clone())
}

fn read<T: Default>(get: impl Fn(&Project) -> T) -> T {
    ctx()
        .project
        .with(|p| p.as_ref().map(get).unwrap_or_default())
}

pub fn text(
    label: &'static str,
    key: &'static str,
    get: impl Fn(&Project) -> String + Copy + Send + Sync + 'static,
    set: impl Fn(&mut Project, String) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let c = ctx();
    view! {
        <div class="field" data-key=key>
            <label>{label}</label>
            <input type="text" aria-label=label
                prop:value=move || read(get)
                prop:readOnly=move || c.read_only()
                on:input=move |ev| { let v = event_target_value(&ev); c.edit_at(key, |p| set(p, v)) } />
        </div>
    }
}

pub fn text_opt(
    label: &'static str,
    key: &'static str,
    get: impl Fn(&Project) -> Option<String> + Copy + Send + Sync + 'static,
    set: impl Fn(&mut Project, Option<String>) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    text(
        label,
        key,
        move |p| get(p).unwrap_or_default(),
        move |p, v| set(p, opt(v)),
    )
}

pub fn area_opt(
    label: &'static str,
    key: &'static str,
    get: impl Fn(&Project) -> Option<String> + Copy + Send + Sync + 'static,
    set: impl Fn(&mut Project, Option<String>) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let c = ctx();
    view! {
        <div class="field wide" data-key=key>
            <label>{label}</label>
            <textarea aria-label=label
                prop:value=move || read(move |p| get(p).unwrap_or_default())
                prop:readOnly=move || c.read_only()
                on:input=move |ev| { let v = event_target_value(&ev); c.edit_at(key, |p| set(p, opt(v))) }></textarea>
        </div>
    }
}

pub fn number(
    label: &'static str,
    key: &'static str,
    get: impl Fn(&Project) -> u32 + Copy + Send + Sync + 'static,
    set: impl Fn(&mut Project, u32) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    text(
        label,
        key,
        move |p| get(p).to_string(),
        move |p, v| {
            if let Ok(n) = v.trim().parse() {
                set(p, n);
            }
        },
    )
}

pub fn number_opt(
    label: &'static str,
    key: &'static str,
    get: impl Fn(&Project) -> Option<u32> + Copy + Send + Sync + 'static,
    set: impl Fn(&mut Project, Option<u32>) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    text(
        label,
        key,
        move |p| get(p).map(|n| n.to_string()).unwrap_or_default(),
        move |p, v| {
            let t = v.trim();
            if t.is_empty() {
                set(p, None);
            } else if let Ok(n) = t.parse() {
                set(p, Some(n));
            }
        },
    )
}

/// Comma-separated integers, e.g. exit codes.
pub fn ints(
    label: &'static str,
    key: &'static str,
    get: impl Fn(&Project) -> Vec<i64> + Copy + Send + Sync + 'static,
    set: impl Fn(&mut Project, Vec<i64>) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    text(
        label,
        key,
        move |p| {
            get(p)
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        },
        move |p, v| {
            let parsed: Result<Vec<i64>, _> = v
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::parse)
                .collect();
            if let Ok(list) = parsed {
                set(p, list);
            }
        },
    )
}

pub fn toggle(
    label: &'static str,
    key: &'static str,
    hint: &'static str,
    get: impl Fn(&Project) -> bool + Copy + Send + Sync + 'static,
    set: impl Fn(&mut Project, bool) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let c = ctx();
    view! {
        <label class="toggle" data-key=key>
            <input type="checkbox"
                prop:checked=move || read(get)
                prop:disabled=move || c.read_only()
                on:change=move |ev| { let v = event_target_checked(&ev); c.edit_at(key, |p| set(p, v)) } />
            <span>{label}<small>{hint}</small></span>
        </label>
    }
}

/// A select over fixed `(value, label)` options.
pub fn select(
    label: &'static str,
    key: &'static str,
    options: &'static [(&'static str, &'static str)],
    get: impl Fn(&Project) -> String + Copy + Send + Sync + 'static,
    set: impl Fn(&mut Project, String) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let c = ctx();
    view! {
        <div class="field" data-key=key>
            <label>{label}</label>
            <select aria-label=label
                prop:disabled=move || c.read_only()
                on:change=move |ev| { let v = event_target_value(&ev); c.edit_at(key, |p| set(p, v)) }>
                {options.iter().map(|(v, l)| {
                    let v = *v;
                    view! { <option value=v selected=move || read(get) == v>{*l}</option> }
                }).collect_view()}
            </select>
        </div>
    }
}

/// The serde name of a unit enum value, e.g. `Arch::X64` → `x64`.
pub fn tag<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

pub fn untag<T: serde::de::DeserializeOwned>(s: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(s.into())).ok()
}

/// The app's icon, or its initials on a coloured tile.
pub fn app_icon(url: Option<String>, name: String, size: &'static str) -> AnyView {
    match url {
        Some(u) => view! { <img class=format!("appimg {size}") src=u alt="" /> }.into_any(),
        None => {
            let initials: String = name
                .split_whitespace()
                .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
                .take(2)
                .collect::<String>()
                .to_uppercase();
            let hue = name
                .bytes()
                .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()))
                % 360;
            view! {
                <span class=format!("appicon {size}") style=format!("background:hsl({hue} 45% 42%)")>
                    {if initials.is_empty() { "?".to_string() } else { initials }}
                </span>
            }
            .into_any()
        }
    }
}

pub fn bytes(n: u64) -> String {
    if n >= 1 << 20 {
        format!("{:.1} MB", n as f64 / f64::from(1 << 20))
    } else if n >= 1 << 10 {
        format!("{} KB", n >> 10)
    } else {
        format!("{n} B")
    }
}
