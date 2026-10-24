//! 5 Upgrade: earlier versions removed before the install steps, with
//! `Uninstall-ADTApplication`. They run in Pre-Install, after the welcome dialog.

use adtwrap_types::{ApplicationType, NameMatch, UpgradeRule};
use leptos::prelude::*;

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

fn rule_editor(c: Ctx, i: usize, kind: &'static str) -> impl IntoView {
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
                <button class="btn small" type="button" prop:disabled=move || c.read_only()
                    on:click=move |_| c.remove(format!("Upgrade rule {} removed", i + 1), |p| { if i < p.upgrade.len() { p.upgrade.remove(i); } })>"Remove"</button>
            </h3>
            {body}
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
    view! {
        {head("Upgrade", "Earlier versions removed before installing, after the welcome dialog has closed the application. Rules run in order.")}
        {diagnostics(Step::Upgrade)}
        <For each=rows key=|r| *r children=move |(i, kind)| rule_editor(c, i, kind) />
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
        </div>
    }
}
