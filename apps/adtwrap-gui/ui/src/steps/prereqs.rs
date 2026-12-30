//! The prerequisites on the Actions step: runtimes the app needs, installed at the start of
//! Pre-Install (and Pre-Repair) wherever their detection rules do not find them, and never
//! removed again. They are a lane above the steps' lanes; one picked is edited below them.

use adtwrap_types::{Prerequisite, VariantArch};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::detection::{List, add_buttons, rule_list};
use crate::api;
use crate::state::Ctx;

fn get<T>(c: Ctx, i: usize, f: impl FnOnce(&Prerequisite) -> T) -> Option<T> {
    c.project
        .with(|p| p.as_ref().and_then(|p| p.prerequisites.get(i)).map(f))
}

/// Edits prerequisite `i`; `field` names what changes, as in `prerequisites[0].file`.
fn set(c: Ctx, i: usize, field: &str, f: impl FnOnce(&mut Prerequisite)) {
    c.edit_at(format!("prerequisites[{i}].{field}"), |p| {
        if let Some(x) = p.prerequisites.get_mut(i) {
            f(x);
        }
    });
}

/// The prerequisite a diagnostic location points at: `Some(None)` for the list itself.
pub fn target(location: &str) -> Option<Option<usize>> {
    let rest = location.strip_prefix("prerequisites")?;
    if rest.is_empty() || rest.starts_with('.') {
        return Some(None);
    }
    Some(rest.strip_prefix('[')?.split(']').next()?.parse().ok())
}

fn arch_label(a: VariantArch) -> &'static str {
    match a {
        VariantArch::X64 => "x64",
        VariantArch::X86 => "32-bit",
        VariantArch::Arm64 => "Arm64",
    }
}

/// The lane of prerequisites: one card each, and Add prerequisite…. Picking one clears the
/// step picked in the lanes below (`step`).
pub fn lane(c: Ctx, sel: RwSignal<Option<usize>>, step: RwSignal<Option<usize>>) -> impl IntoView {
    let count = Memo::new(move |_| {
        c.project
            .with(|p| p.as_ref().map_or(0, |p| p.prerequisites.len()))
    });
    // The one just added is picked once the package is read again.
    let pick_new = RwSignal::new(None::<usize>);
    Effect::new(move |_| {
        let n = count.get();
        if let Some(before) = pick_new.get_untracked()
            && n > before
        {
            pick_new.set(None);
            step.set(None);
            sel.set(Some(n - 1));
        }
    });
    let adding = RwSignal::new(false);
    let add = move |_| {
        let Some(dir) = c.project_dir() else { return };
        adding.set(true);
        spawn_local(async move {
            let Ok(Some(path)) =
                api::call::<Option<String>>("pick_file", json!({ "kind": "prerequisite" })).await
            else {
                adding.try_set(false);
                return;
            };
            // The add rewrites the project file: what is waiting goes first.
            if !c.saved().await {
                adding.try_set(false);
                return;
            }
            let before = count.get_untracked();
            let r = api::call::<Vec<String>>(
                "add_prerequisite",
                json!({ "project_dir": dir.clone(), "installer": path.clone(), "variant": null }),
            )
            .await;
            adding.try_set(false);
            match r {
                Ok(changes) => {
                    c.note(format!(
                        "Added {} as a prerequisite: {}",
                        super::file_name(&path),
                        changes.join("; ")
                    ));
                    if c.project_dir().as_deref() == Some(dir.as_str()) {
                        // What an MSIX needs goes into its install step, not into this list.
                        let lower = path.to_ascii_lowercase();
                        if !lower.ends_with(".appx") && !lower.ends_with(".msix") {
                            pick_new.set(Some(before));
                        }
                        c.reload();
                    }
                }
                Err(e) => c.fail(e),
            }
        });
    };
    let cards = move || {
        let list: Vec<(usize, Prerequisite)> = c.project.with(|p| {
            p.as_ref().map_or(Vec::new(), |p| {
                p.prerequisites.iter().cloned().enumerate().collect()
            })
        });
        list.into_iter()
            .map(|(i, x)| {
                let name = if x.name.trim().is_empty() {
                    x.file_name().to_string()
                } else {
                    x.name.clone()
                };
                let pick = move || {
                    step.set(None);
                    sel.set(Some(i));
                };
                view! {
                    <div class="card" role="button" tabindex="0" aria-current=move || (sel.get() == Some(i)).to_string()
                        on:click=move |_| pick()
                        on:keydown=move |ev| if ev.key() == "Enter" || ev.key() == " " { ev.prevent_default(); pick() }>
                        <div class="row">
                            <span class="cmd">{name}</span>
                            {x.only_on.map(|a| view! { <span class="badge kind" title="Installed only on Windows of this architecture">{arch_label(a)}</span> })}
                            {x.variant_name().map(|v| view! { <span class="badge kind" title="Installed only where this variant applies">{v.to_string()}</span> })}
                            {x.detection.is_empty().then(|| view! { <span class="badge warn" title="Without a rule it is installed again at every installation">"no rule"</span> })}
                        </div>
                        <div class="desc mono">{format!("Files\\{}", x.file.trim())}</div>
                    </div>
                }
            })
            .collect_view()
    };
    view! {
        <div class="lane prerequisites" data-key="prerequisites">
            <header><b>"Prerequisites"</b>
                <span class="hint">"Installed first, where missing; never removed"</span>
                <span class="spacer"></span>
                <button class="btn small" type="button"
                    title="An offline installer (EXE or MSI) of a runtime the app needs, such as Visual C++, .NET or WebView2, or the .appx or .msix of a framework an MSIX needs"
                    prop:disabled=move || c.read_only() || adding.get() on:click=add>
                    {move || if adding.get() { "Adding…" } else { "Add prerequisite…" }}</button>
            </header>
            {cards}
        </div>
    }
}

/// A text field of prerequisite `i`, across the editor's width.
fn text(
    c: Ctx,
    i: usize,
    field: &'static str,
    label: &'static str,
    read: fn(&Prerequisite) -> String,
    write: fn(&mut Prerequisite, String),
) -> impl IntoView {
    view! {
        <div class="field wide" data-key=format!("prerequisites[{i}].{field}")>
            <label>{label}</label>
            <input type="text" class:mono=field != "name" aria-label=label
                prop:value=move || get(c, i, read).unwrap_or_default()
                prop:readOnly=move || c.read_only()
                on:input=move |ev| { let v = event_target_value(&ev); set(c, i, field, |x| write(x, v)) } />
        </div>
    }
}

/// The editor of prerequisite `i`: what installs it, where, and the rules that find it.
pub fn editor(c: Ctx, i: usize, sel: RwSignal<Option<usize>>) -> impl IntoView {
    let variants = Memo::new(move |_| {
        c.project.with(|p| {
            p.as_ref().map_or(Vec::new(), |p| {
                p.variants
                    .iter()
                    .map(|v| v.name.trim().to_string())
                    .collect::<Vec<_>>()
            })
        })
    });
    let only_on = move || {
        get(c, i, |x| x.only_on.map(|a| crate::widgets::tag(&a)))
            .flatten()
            .unwrap_or_default()
    };
    let codes_bad = RwSignal::new(false);
    let codes = move || {
        get(c, i, |x| {
            x.success_exit_codes
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
    };
    let remove = move |_| {
        sel.set(None);
        c.remove(format!("Prerequisite {} removed", i + 1), |p| {
            if i < p.prerequisites.len() {
                p.prerequisites.remove(i);
            }
        });
    };
    let up = move |_| {
        c.edit_at("prerequisites", |p| {
            if i > 0 && i < p.prerequisites.len() {
                p.prerequisites.swap(i - 1, i);
            }
        });
        sel.set(Some(i - 1));
    };
    view! {
        <section class="group" style="margin-top:14px" data-key=format!("prerequisites[{i}]")>
            <h3>{format!("Prerequisite {}", i + 1)}<span class="spacer"></span>
                <Show when=move || { i > 0 }>
                    <button class="btn small" type="button" title="Install it before the one above"
                        prop:disabled=move || c.read_only() on:click=up>"Move up"</button>
                </Show>
                <button aria-label=format!("Remove prerequisite {}", i + 1) class="btn small" type="button" prop:disabled=move || c.read_only() on:click=remove>"Remove"</button>
            </h3>
            <p class="note">"Installed at the start of Pre-Install and Pre-Repair, before earlier versions are removed, wherever its rules do not find it; checked again afterwards. The package never removes it. The installer must be an offline one in Files."</p>
            <div class="grid">
                {text(c, i, "name", "Name", |x| x.name.clone(), |x, v| x.name = v)}
                {text(c, i, "file", "Installer in Files", |x| x.file.clone(), |x, v| x.file = v)}
                {text(c, i, "arguments", "Arguments (an MSI's are added to the toolkit's silent ones)",
                    |x| x.arguments.clone().unwrap_or_default(),
                    |x, v| x.arguments = (!v.trim().is_empty()).then_some(v))}
                <div class="field" data-key=format!("prerequisites[{i}].only_on")>
                    <label>"Only on"</label>
                    <select aria-label="Only on" prop:disabled=move || c.read_only()
                        on:change=move |ev| {
                            let v = event_target_value(&ev);
                            set(c, i, "only_on", |x| x.only_on = crate::widgets::untag(&v));
                        }>
                        {[("", "Every Windows"), ("x64", "x64 Windows"), ("x86", "32-bit Windows"), ("arm64", "Arm64 Windows")]
                            .into_iter()
                            .map(|(v, l)| view! { <option value=v prop:selected=move || only_on() == v>{l}</option> })
                            .collect_view()}
                    </select>
                </div>
                <Show when=move || variants.with(|v| !v.is_empty())>
                    <div class="field" data-key=format!("prerequisites[{i}].variant")>
                        <label>"Variant"</label>
                        <select aria-label="Variant" prop:disabled=move || c.read_only()
                            on:change=move |ev| {
                                let v = event_target_value(&ev);
                                set(c, i, "variant", |x| x.variant = (!v.is_empty()).then_some(v));
                            }>
                            <option value="" prop:selected=move || get(c, i, |x| x.variant_name().is_none()).unwrap_or(true)>"Every variant"</option>
                            {move || variants.get().into_iter().map(|name| {
                                let n = name.clone();
                                view! { <option value=name.clone()
                                    prop:selected=move || get(c, i, |x| x.variant_name().is_some_and(|v| v.eq_ignore_ascii_case(&n))).unwrap_or(false)>{name.clone()}</option> }
                            }).collect_view()}
                        </select>
                    </div>
                </Show>
                <div class="field" data-key=format!("prerequisites[{i}].success_exit_codes")>
                    <label>"Exit codes that mean it is in place"</label>
                    <input type="text" class="mono" aria-label="Exit codes that mean it is in place"
                        class:invalid=move || codes_bad.get()
                        prop:value=codes
                        prop:readOnly=move || c.read_only()
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            let parsed: Result<Vec<i32>, _> = v
                                .split(',')
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::parse::<i32>)
                                .collect();
                            match parsed {
                                Ok(list) => {
                                    codes_bad.set(false);
                                    set(c, i, "success_exit_codes", |x| x.success_exit_codes = list);
                                }
                                Err(_) => codes_bad.set(true),
                            }
                        } />
                    <small class="hint">"Restart codes count as well, as for the package. 1638: a newer version is there already."</small>
                </div>
            </div>
            <h3 style="margin:16px 0 6px">"Found by"</h3>
            <p class="note">"Every rule must match for it to count as installed. A rule that accepts a newer version leaves a computer that has one alone."</p>
            {rule_list(c, List::Prerequisite(i), "No rules yet: without one it would be installed again at every installation.")}
            <div class="row-actions">{add_buttons(c, List::Prerequisite(i))}</div>
        </section>
    }
}
