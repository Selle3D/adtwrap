//! 5 Upgrade: earlier versions removed before the install steps, with
//! `Uninstall-ADTApplication`. They run in Pre-Install, after the welcome dialog.

use adtwrap_types::preview::RulePreview;
use adtwrap_types::{ApplicationType, NameMatch, UpgradeRule};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::{diagnostics, head};
use crate::state::{Ctx, Step, ctx};
use crate::widgets::{tag, untag};

fn rule<T>(c: Ctx, i: usize, f: impl FnOnce(&UpgradeRule) -> T) -> Option<T> {
    c.project
        .with(|p| p.as_ref().and_then(|p| p.upgrade.get(i)).map(f))
}

/// Edits rule `i`; `field` names what changes, as in `upgrade[0].name`.
fn edit(c: Ctx, i: usize, field: &str, f: impl FnOnce(&mut UpgradeRule)) {
    c.edit_at(format!("upgrade[{i}].{field}"), |p| {
        if let Some(r) = p.upgrade.get_mut(i) {
            f(r);
        }
    });
}

fn opt(v: String) -> Option<String> {
    (!v.trim().is_empty()).then_some(v)
}

fn field(
    c: Ctx,
    i: usize,
    name: &'static str,
    label: &'static str,
    mono: bool,
    get: fn(&UpgradeRule) -> Option<String>,
    set: fn(&mut UpgradeRule, String),
) -> impl IntoView {
    view! {
        <div class="field">
            <label>{label}</label>
            <input type="text" class:mono=mono aria-label=label
                prop:value=move || rule(c, i, get).flatten().unwrap_or_default()
                prop:readOnly=move || c.read_only()
                on:input=move |ev| { let v = event_target_value(&ev); edit(c, i, name, |r| set(r, v)) } />
        </div>
    }
}

fn choose(
    c: Ctx,
    i: usize,
    name: &'static str,
    label: &'static str,
    options: &'static [(&'static str, &'static str)],
    get: fn(&UpgradeRule) -> Option<String>,
    set: fn(&mut UpgradeRule, String),
) -> impl IntoView {
    view! {
        <div class="field">
            <label>{label}</label>
            <select aria-label=label prop:disabled=move || c.read_only()
                on:change=move |ev| { let v = event_target_value(&ev); edit(c, i, name, |r| set(r, v)) }>
                {options.iter().map(|(v, l)| {
                    let v = *v;
                    view! { <option value=v selected=move || rule(c, i, get).flatten().as_deref() == Some(v)>{*l}</option> }
                }).collect_view()}
            </select>
        </div>
    }
}

/// What one rule matched on this computer, from the last preview.
fn preview_table(found: RulePreview, has_arguments: bool) -> impl IntoView {
    if !found.error.is_empty() {
        return view! { <p class="err-text">{found.error}</p> }.into_any();
    }
    if found.apps.is_empty() {
        return view! { <p class="note">"On this computer the rule matches nothing."</p> }
            .into_any();
    }
    let removed = found.apps.iter().filter(|a| a.removed).count();
    // With arguments of its own the rule already says how to run the uninstaller quietly.
    let plain = !has_arguments && found.apps.iter().any(|a| a.removed && a.command == "plain");
    let rows = found
        .apps
        .into_iter()
        .map(|a| {
            let scope = match a.scope.as_str() {
                "user" => "this user",
                "machine32" => "computer (32-bit)",
                _ => "computer",
            };
            let what = if a.removed {
                if a.msi {
                    "Removed (MSI)".to_string()
                } else if a.command == "plain" {
                    "Removed (EXE, UninstallString)".to_string()
                } else {
                    "Removed (EXE)".to_string()
                }
            } else {
                format!("Left: {}", a.why)
            };
            view! {
                <tr class:left=!a.removed>
                    <td>{a.name}</td>
                    <td class="mono">{a.version}</td>
                    <td>{a.publisher}</td>
                    <td>{scope}</td>
                    <td>{what}</td>
                </tr>
            }
        })
        .collect_view();
    view! {
        <p class="note">{format!("On this computer the rule removes {removed} of the applications it matches:")}</p>
        <div class="tablewrap"><table class="list">
            <thead><tr><th>"Name"</th><th>"Version"</th><th>"Publisher"</th><th>"Installed for"</th><th>"Outcome"</th></tr></thead>
            <tbody>{rows}</tbody>
        </table></div>
        {plain.then(|| view! {
            <p class="note">"An EXE without a QuietUninstallString is removed with its UninstallString, which may show the uninstaller's own windows. Give the rule the uninstaller's silent arguments."</p>
        })}
    }
    .into_any()
}

fn rule_editor(
    c: Ctx,
    i: usize,
    kind: &'static str,
    found: RwSignal<Option<Result<Vec<RulePreview>, String>>>,
) -> impl IntoView {
    let body = if kind == "product-code" {
        view! {
            <div class="grid">
                {field(c, i, "product_code", "Product code", true,
                    |r| match r { UpgradeRule::ProductCode { product_code, .. } => Some(product_code.clone()), _ => None },
                    |r, v| if let UpgradeRule::ProductCode { product_code, .. } = r { *product_code = v })}
                {field(c, i, "description", "Description", false,
                    |r| match r { UpgradeRule::ProductCode { description, .. } => description.clone(), _ => None },
                    |r, v| if let UpgradeRule::ProductCode { description, .. } = r { *description = opt(v) })}
            </div>
        }
        .into_any()
    } else {
        view! {
            <div class="grid">
                {field(c, i, "name", "Display name", false,
                    |r| match r { UpgradeRule::Name { name, .. } => Some(name.clone()), _ => None },
                    |r, v| if let UpgradeRule::Name { name, .. } = r { *name = v })}
                {choose(c, i, "name_match", "Match", &[("contains", "contains"), ("exact", "is exactly"), ("wildcard", "wildcard"), ("regex", "regular expression")],
                    |r| match r { UpgradeRule::Name { name_match, .. } => Some(tag(name_match)), _ => None },
                    |r, v| if let (UpgradeRule::Name { name_match, .. }, Some(m)) = (r, untag::<NameMatch>(&v)) { *name_match = m })}
                {choose(c, i, "application_type", "Installed by", &[("all", "MSI or EXE"), ("msi", "MSI"), ("exe", "EXE")],
                    |r| match r { UpgradeRule::Name { application_type, .. } => Some(tag(application_type)), _ => None },
                    |r, v| if let (UpgradeRule::Name { application_type, .. }, Some(t)) = (r, untag::<ApplicationType>(&v)) { *application_type = t })}
                {field(c, i, "older_than", "Only versions older than", true,
                    |r| match r { UpgradeRule::Name { older_than, .. } => older_than.clone(), _ => None },
                    |r, v| if let UpgradeRule::Name { older_than, .. } = r { *older_than = opt(v) })}
                {field(c, i, "exe_arguments", "EXE uninstaller arguments", true,
                    |r| match r { UpgradeRule::Name { exe_arguments, .. } => exe_arguments.clone(), _ => None },
                    |r, v| if let UpgradeRule::Name { exe_arguments, .. } = r { *exe_arguments = opt(v) })}
                {field(c, i, "description", "Description", false,
                    |r| match r { UpgradeRule::Name { description, .. } => description.clone(), _ => None },
                    |r, v| if let UpgradeRule::Name { description, .. } = r { *description = opt(v) })}
            </div>
        }
        .into_any()
    };
    let title = if kind == "product-code" {
        "Product code"
    } else {
        "By name"
    };
    view! {
        <section class="group" data-key=format!("upgrade[{i}]") on:click=move |_| c.span.set(Some(format!("upgrade[{i}]")))>
            <h3><span class="badge kind">{title}</span>{format!("Rule {}", i + 1)}<span class="spacer"></span>
                <button aria-label=format!("Remove upgrade rule {}", i + 1) class="btn small" type="button" prop:disabled=move || c.read_only()
                    on:click=move |_| c.remove(format!("Upgrade rule {} removed", i + 1), |p| { if i < p.upgrade.len() { p.upgrade.remove(i); } })>"Remove"</button>
            </h3>
            {body}
            {move || found.with(|f| match f {
                Some(Ok(list)) => list.iter().find(|r| r.rule == i).cloned().map(|r| {
                    let args = c.project.with_untracked(|p| p.as_ref().and_then(|p| p.upgrade.get(i)).is_some_and(|r| matches!(r,
                        UpgradeRule::Name { exe_arguments: Some(a), .. } if !a.trim().is_empty())));
                    preview_table(r, args).into_any()
                }),
                _ => None,
            })}
        </section>
    }
}

pub fn view() -> impl IntoView {
    let c = ctx();
    c.span.set(c.project.with_untracked(|p| {
        p.as_ref()
            .filter(|p| !p.upgrade.is_empty())
            .map(|_| "upgrade[0]".to_string())
    }));
    let rows = move || {
        c.project.with(|p| {
            p.as_ref()
                .map(|p| {
                    p.upgrade
                        .iter()
                        .enumerate()
                        .map(|(i, r)| {
                            (
                                i,
                                match r {
                                    UpgradeRule::ProductCode { .. } => "product-code",
                                    UpgradeRule::Name { .. } => "name",
                                },
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    };
    let this_app = move |_| {
        c.edit(|p| {
            let rule = UpgradeRule::Name {
                name: p.app.name.clone(),
                name_match: NameMatch::Contains,
                application_type: ApplicationType::All,
                older_than: Some(p.app.version.clone()),
                exe_arguments: None,
                description: None,
            };
            p.upgrade.push(rule);
        })
    };
    // What the rules match on this computer; cleared by any edit, as it no longer holds.
    let found: RwSignal<Option<Result<Vec<RulePreview>, String>>> = RwSignal::new(None);
    let busy = RwSignal::new(false);
    Effect::new(move |_| {
        c.project.track();
        found.set(None);
    });
    let check = move |_| {
        let Some(project) = c.project.get_untracked() else {
            return;
        };
        busy.set(true);
        spawn_local(async move {
            let r = crate::api::call::<Vec<RulePreview>>(
                "upgrade_preview",
                json!({ "project": project }),
            )
            .await;
            found.set(Some(r));
            busy.set(false);
        });
    };
    view! {
        {head("Upgrade", "Earlier versions removed before installing, after the welcome dialog has closed the application. Rules run in order.")}
        {diagnostics(Step::Upgrade)}
        <For each=rows key=|r| *r children=move |(i, kind)| rule_editor(c, i, kind, found) />
        <Show when=move || rows().is_empty()>
            <p class="note">"No earlier versions are removed. An MSI that upgrades itself (MajorUpgrade) needs nothing here."</p>
        </Show>
        <div class="row-actions">
            <button class="btn" type="button" prop:disabled=move || c.read_only() on:click=this_app>"+ Older versions of this app"</button>
            <button class="btn" type="button" prop:disabled=move || c.read_only()
                on:click=move |_| c.edit(|p| p.upgrade.push(UpgradeRule::Name {
                    name: String::new(), name_match: NameMatch::Contains, application_type: ApplicationType::All,
                    older_than: None, exe_arguments: None, description: None }))>"+ By name"</button>
            <button class="btn" type="button" prop:disabled=move || c.read_only()
                on:click=move |_| c.edit(|p| p.upgrade.push(UpgradeRule::ProductCode { product_code: String::new(), description: None }))>"+ Product code"</button>
            <span class="spacer"></span>
            <button class="btn" type="button" prop:disabled=move || busy.get() || rows().is_empty()
                on:click=check>{move || if busy.get() { "Checking…" } else { "Check on this computer" }}</button>
        </div>
        <p class="note">"Check on this computer lists the installed applications each rule matches and what the toolkit would do with them, read from the registry as Uninstall-ADTApplication reads it. Nothing is removed."</p>
        {move || found.with(|f| match f {
            Some(Err(e)) => Some(view! { <p class="err-text">{e.clone()}</p> }),
            _ => None,
        })}
    }
}
