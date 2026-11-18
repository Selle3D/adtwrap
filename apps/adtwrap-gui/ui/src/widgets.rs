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

/// A text field whose text must parse as a value: what does not is said under the field,
/// which is marked, and the project keeps its last good value until the text parses again.
fn parsed_text<T: 'static>(
    label: &'static str,
    key: &'static str,
    get: impl Fn(&Project) -> String + Copy + Send + Sync + 'static,
    parse: impl Fn(&str) -> Result<T, String> + Copy + Send + Sync + 'static,
    set: impl Fn(&mut Project, T) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let c = ctx();
    let error = RwSignal::new(None::<String>);
    let id = format!("field-{}", key.replace(['.', '[', ']'], "-"));
    let error_id = format!("{id}-error");
    let described = error_id.clone();
    view! {
        <div class="field" data-key=key>
            <label for=id.clone()>{label}</label>
            <input type="text" id=id class:invalid=move || error.with(Option::is_some)
                aria-invalid=move || error.with(Option::is_some).to_string()
                aria-describedby=move || error.with(Option::is_some).then(|| described.clone())
                // The project's value is put in again when it changes (Undo, another edit):
                // what was said about the text before no longer applies.
                prop:value=move || {
                    let v = read(get);
                    if error.with_untracked(Option::is_some) {
                        error.set(None);
                    }
                    v
                }
                prop:readOnly=move || c.read_only()
                on:input=move |ev| {
                    let v = event_target_value(&ev);
                    match parse(&v) {
                        Ok(x) => {
                            error.set(None);
                            c.edit_at(key, |p| set(p, x));
                        }
                        Err(why) => error.set(Some(why)),
                    }
                } />
            {move || error.get().map(|e| view! { <span class="field-error" id=error_id.clone()>{e}</span> })}
        </div>
    }
}

/// `t` as a whole number from 0 up, or why it is not one.
fn whole(t: &str) -> Result<u32, String> {
    t.trim().parse().map_err(|_| {
        format!(
            "Not taken: \"{}\" is not a whole number of 0 or more",
            t.trim()
        )
    })
}

pub fn number(
    label: &'static str,
    key: &'static str,
    get: impl Fn(&Project) -> u32 + Copy + Send + Sync + 'static,
    set: impl Fn(&mut Project, u32) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    parsed_text(label, key, move |p| get(p).to_string(), whole, set)
}

pub fn number_opt(
    label: &'static str,
    key: &'static str,
    get: impl Fn(&Project) -> Option<u32> + Copy + Send + Sync + 'static,
    set: impl Fn(&mut Project, Option<u32>) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    parsed_text(
        label,
        key,
        move |p| get(p).map(|n| n.to_string()).unwrap_or_default(),
        |v| match v.trim() {
            "" => Ok(None),
            t => whole(t).map(Some),
        },
        set,
    )
}

/// Comma-separated integers, e.g. exit codes.
pub fn ints(
    label: &'static str,
    key: &'static str,
    get: impl Fn(&Project) -> Vec<i64> + Copy + Send + Sync + 'static,
    set: impl Fn(&mut Project, Vec<i64>) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    parsed_text(
        label,
        key,
        move |p| {
            get(p)
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        },
        parse_ints,
        set,
    )
}

/// Whole numbers separated by commas; why not, naming the part that is not one.
fn parse_ints(v: &str) -> Result<Vec<i64>, String> {
    v.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.parse().map_err(|_| {
                format!(
                    "Not taken: \"{s}\" is not a whole number; separate the numbers with commas"
                )
            })
        })
        .collect()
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
                prop:value=move || read(get)
                on:change=move |ev| { let v = event_target_value(&ev); c.edit_at(key, |p| set(p, v)) }>
                {options.iter().map(|(v, l)| {
                    let v = *v;
                    view! { <option value=v prop:selected=move || read(get) == v>{*l}</option> }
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

/// A state mark (`dot`, `dot ok`, `dot warn`, `dot err`) as a glyph with its meaning as an
/// accessible name: ✓, !, ✗ or ○, so the state does not depend on colour alone. An empty
/// `text` means there is no state to tell, and nothing is shown.
pub fn state_mark(class: &'static str, text: String) -> impl IntoView {
    let glyph = match class {
        "dot ok" => "✓",
        "dot warn" => "!",
        "dot err" => "✗",
        _ => "○",
    };
    // The name is the first line ("2 of 6 checks done"); the tooltip has the rest.
    let name = text.lines().next().unwrap_or_default().to_string();
    (!text.is_empty()).then(|| {
        view! { <span class=class role="img" aria-label=name title=text>{glyph}</span> }
    })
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

/// A log pane over `lines`, which only grow until they are cleared. A new line adds one
/// row and leaves the others as they are; `classify` gives a line its class (`ok`, `warn`,
/// `dim` or none). The pane follows the newest line while it is scrolled to the bottom,
/// and stays where it is once you scroll up to read.
pub fn log_view(lines: RwSignal<Vec<String>>, classify: fn(&str) -> &'static str) -> impl IntoView {
    let pane = NodeRef::<leptos::html::Div>::new();
    // Whether the pane was at the bottom before the newest lines came in.
    let follow = StoredValue::new(true);
    // Where the pane last scrolled itself to: a scroll event that reports a place below
    // it is the pane's own, even when more lines came in meanwhile.
    let pinned = StoredValue::new(0i32);
    // The length last shown and how often the log was cleared.
    let epoch = StoredValue::new((0usize, 0u64));
    let at_bottom =
        |el: &web_sys::HtmlElement| el.scroll_top() + el.client_height() >= el.scroll_height() - 4;
    let count = Memo::new(move |_| lines.with(Vec::len));
    Effect::new(move |_| {
        if count.get() == 0 {
            // A new log starts at the bottom.
            follow.set_value(true);
            pinned.set_value(0);
            return;
        }
        if follow.get_value() {
            request_animation_frame(move || {
                if let Some(Some(el)) = pane.try_get_untracked() {
                    el.set_scroll_top(el.scroll_height());
                    pinned.try_set_value(el.scroll_top());
                }
            });
        }
    });
    view! {
        <div class="log mt-12" node_ref=pane hidden=move || count.get() == 0
            on:scroll=move |ev| {
                let el = event_target::<web_sys::HtmlElement>(&ev);
                // Only scrolling up from where the pane put itself stops following.
                let moved_up = el.scroll_top() < pinned.get_value() - 2;
                follow.set_value(at_bottom(&el) || (follow.get_value() && !moved_up));
            }>
            <For each=move || {
                // Rows are keyed by their place, and by how often the log was cleared, so a
                // log cleared and refilled at once gets rows of its own.
                let len = count.get();
                let (before, mut cleared) = epoch.get_value();
                if len < before {
                    cleared += 1;
                }
                epoch.set_value((len, cleared));
                (0..len).map(move |n| (cleared, n)).collect::<Vec<_>>()
            } key=|k| *k children=move |(_, n)| {
                // Read once: a line never changes after it came in.
                let line = lines.with_untracked(|l| l.get(n).cloned()).unwrap_or_default();
                let class = classify(&line);
                view! { <div class=class>{line}</div> }
            } />
        </div>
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_that_do_not_parse_say_why() {
        assert_eq!(parse_ints("0, 1641,3010"), Ok(vec![0, 1641, 3010]));
        assert_eq!(parse_ints(" , "), Ok(vec![]));
        assert!(parse_ints("0, 16x1").unwrap_err().contains("\"16x1\""));
        assert_eq!(whole(" 42 "), Ok(42));
        assert!(whole("-1").unwrap_err().contains("\"-1\""));
        assert!(whole("abc").is_err());
    }
}
