//! 2 Source: the package's files and what was read from the installer.

use adtwrap_types::{DeploymentKind, Variant, VariantArch};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::{diagnostics, head};
use crate::api;
use crate::state::{Ctx, Step, ctx};
use crate::widgets::{tag, untag};

pub fn view() -> impl IntoView {
    let c = ctx();
    c.span.set(None);
    // Copying a large installer to a share takes a while; one import at a time.
    let importing = RwSignal::new(false);
    let import = move |_| {
        let Some(dir) = c.project_dir() else { return };
        importing.set(true);
        spawn_local(async move {
            let Ok(Some(path)) =
                api::call::<Option<String>>("pick_file", json!({ "kind": "installer" })).await
            else {
                importing.try_set(false);
                return;
            };
            // Save what is pending first: the import rewrites the project file.
            if !c.saved().await {
                importing.try_set(false);
                return;
            }
            let name = c.package_name();
            let r = api::call::<Vec<String>>(
                "import_installer",
                json!({ "project_dir": dir.clone(), "installer": path.clone() }),
            )
            .await;
            importing.try_set(false);
            match r {
                Ok(changes) => {
                    c.note(format!(
                        "Imported {} into {name}: {}",
                        super::file_name(&path),
                        changes.join("; ")
                    ));
                    if c.project_dir().as_deref() == Some(dir.as_str()) {
                        c.reload();
                    }
                }
                Err(e) => c.fail(e),
            }
        });
    };
    let show = move |sub: &'static str| {
        move |_| {
            let Some(dir) = c.project_dir() else { return };
            spawn_local(async move {
                if let Err(e) = api::run(
                    "show_in_explorer",
                    json!({ "path": format!("{dir}\\{sub}") }),
                )
                .await
                {
                    c.fail(e);
                }
            });
        }
    };
    let files = move || {
        let list = c
            .open
            .with(|o| o.as_ref().map(|o| o.files.clone()).unwrap_or_default());
        if list.is_empty() {
            view! { <p class="note">"Files and SupportFiles are empty. Import the installer, or copy files into the folders."</p> }.into_any()
        } else {
            view! { <ul class="mono" style="margin:0;padding-left:18px">{list.into_iter().map(|f| view! { <li>{f}</li> }).collect_view()}</ul> }.into_any()
        }
    };
    let source = move || {
        c.project.with(|p| {
            p.as_ref().and_then(|p| p.source.clone()).map(|s| {
                let row = |k: &'static str, v: Option<String>| {
                    v.map(|v| view! { <dt>{k}</dt><dd class="mono">{v}</dd> })
                };
                view! {
                    <dl class="kv">
                        <dt>"File"</dt><dd class="mono">{s.file.clone()}</dd>
                        {row("Framework", s.framework.clone())}
                        {row("Product code", s.product_code.clone())}
                        {row("Upgrade code", s.upgrade_code.clone())}
                        {row("Product version", s.product_version.clone())}
                        {row("Signed by", s.signer.clone())}
                        {row("SHA-256", s.sha256.clone())}
                    </dl>
                }
                .into_any()
            })
        })
    };
    // The shortcuts the MSI creates, read from its Shortcut table on import.
    let shortcuts = move || {
        let list = c.project.with(|p| {
            p.as_ref()
                .and_then(|p| p.source.as_ref())
                .map(|s| s.shortcuts.clone())
                .unwrap_or_default()
        });
        if list.is_empty() {
            return None;
        }
        let advertised = list.iter().filter(|s| s.advertised).count();
        let desktop = list.iter().any(|s| s.location == "Desktop");
        let rows = list
            .into_iter()
            .map(|s| {
                view! {
                    <tr>
                        <td>{s.name}</td>
                        <td class="mono">{s.location}</td>
                        <td class="mono">{s.target}</td>
                        <td>{if s.advertised { "Yes" } else { "No" }}</td>
                    </tr>
                }
            })
            .collect_view();
        Some(view! {
            <section class="group">
                <h3>"Shortcuts"</h3>
                <p class="note">"The shortcuts the MSI creates."</p>
                <div class="tablewrap"><table class="list">
                    <thead><tr><th>"Name"</th><th>"Location"</th><th>"Starts"</th><th>"Advertised"</th></tr></thead>
                    <tbody>{rows}</tbody>
                </table></div>
                {(advertised > 0).then(|| view! {
                    <p class="note">"Advertised shortcuts check the MSI's feature when started and can start a Windows Installer repair as the user. "
                        <code>"DISABLEADVTSHORTCUTS=1"</code>" in the install's AdditionalArgumentList makes them ordinary shortcuts."</p>
                })}
                {desktop.then(|| view! {
                    <p class="note">"The MSI puts a shortcut on the public desktop. The snippet \"Remove a public desktop shortcut\" removes it after the install."</p>
                })}
            </section>
        })
    };
    // The file types the MSI registers, read from its Extension and Registry tables.
    let file_types = move || {
        let list = c.project.with(|p| {
            p.as_ref()
                .and_then(|p| p.source.as_ref())
                .map(|s| s.file_types.clone())
                .unwrap_or_default()
        });
        if list.is_empty() {
            return None;
        }
        let advertised = list.iter().any(|f| f.advertised);
        let rows = list
            .into_iter()
            .map(|f| {
                view! {
                    <tr>
                        <td class="mono">{f.extension}</td>
                        <td class="mono">{f.prog_id}</td>
                        <td class="mono">{f.opens_with}</td>
                        <td>{if f.advertised { "Yes" } else { "No" }}</td>
                    </tr>
                }
            })
            .collect_view();
        Some(view! {
            <section class="group">
                <h3>"File types"</h3>
                <p class="note">"The file types the MSI registers. The steps under File types register others, or set default apps with a policy file."</p>
                <div class="tablewrap"><table class="list">
                    <thead><tr><th>"Extension"</th><th>"ProgID"</th><th>"Opens with"</th><th>"Advertised"</th></tr></thead>
                    <tbody>{rows}</tbody>
                </table></div>
                {advertised.then(|| view! {
                    <p class="note">"Opening a file of an advertised type checks the MSI's feature and can start a Windows Installer repair as the user."</p>
                })}
            </section>
        })
    };
    view! {
        {head("Source", "The installer and everything else the package carries. Files land in the package's Files folder, SupportFiles next to it.")}
        {diagnostics(Step::Source)}
        <section class="group">
            <h3>"Files"</h3>
            {files}
            <div class="row-actions">
                <button class="btn" type="button" prop:disabled=move || c.read_only() || importing.get() on:click=import>
                    {move || if importing.get() { "Importing…" } else { "Import installer…" }}</button>
                <button class="btn" type="button" on:click=show("Files")>"Open Files folder"</button>
                <button class="btn" type="button" on:click=show("SupportFiles")>"Open SupportFiles folder"</button>
            </div>
        </section>
        <section class="group">
            <h3>"Installer"</h3>
            {move || source().unwrap_or_else(|| view! { <p class="note">"No installer has been read into this package."</p> }.into_any())}
        </section>
        {variants()}
        {shortcuts}
        {file_types}
    }
}

const ARCHES: &[(&str, &str)] = &[
    ("", "Any"),
    ("x64", "x64"),
    ("x86", "32-bit (x86)"),
    ("arm64", "Arm64"),
];

fn variant<T>(c: Ctx, v: usize, f: impl FnOnce(&Variant) -> T) -> Option<T> {
    c.project
        .with(|p| p.as_ref().and_then(|p| p.variants.get(v)).map(f))
}

/// Edits variant `v`; `field` names what changes, as in `variants[0].name`.
fn edit_variant(c: Ctx, v: usize, field: &str, f: impl FnOnce(&mut Variant)) {
    c.edit_at(format!("variants[{v}].{field}"), |p| {
        if let Some(x) = p.variants.get_mut(v) {
            f(x);
        }
    });
}

/// Renames variant `v`; the steps that named it follow, in the same edit, so Undo takes
/// both back.
fn rename(c: Ctx, v: usize, name: String) {
    let Some(old) = variant(c, v, |x| x.name.clone()) else {
        return;
    };
    // While another variant has the same name, the steps may be that one's: they stay.
    let shared = c.project.with_untracked(|p| {
        p.as_ref().is_some_and(|p| {
            p.variants
                .iter()
                .enumerate()
                .any(|(w, x)| w != v && x.name.trim().eq_ignore_ascii_case(old.trim()))
        })
    });
    let same = |n: &str| !shared && n.trim().eq_ignore_ascii_case(old.trim());
    let mut keys = vec![format!("variants[{v}].name")];
    c.project.with_untracked(|p| {
        if let Some(p) = p {
            for k in DeploymentKind::ALL {
                for (i, a) in p.actions(k).iter().enumerate() {
                    if a.variant.as_deref().is_some_and(same) {
                        keys.push(format!("{}[{i}].variant", k.key()));
                    }
                }
            }
        }
    });
    c.edit_keys(keys, |p| {
        if let Some(x) = p.variants.get_mut(v) {
            x.name = name.clone();
        }
        for k in DeploymentKind::ALL {
            for a in p.actions_mut(k) {
                if a.variant.as_deref().is_some_and(same) {
                    a.variant = Some(name.clone());
                }
            }
        }
    });
}

/// The installers of one package for several architectures or languages: each step and
/// detection rule can belong to one of them.
fn variants() -> impl IntoView {
    let c = ctx();
    let count = Memo::new(move |_| {
        c.project
            .with(|p| p.as_ref().map_or(0, |p| p.variants.len()))
    });
    let importing = RwSignal::new(false);
    let import = move |_| {
        let Some(dir) = c.project_dir() else { return };
        importing.set(true);
        spawn_local(async move {
            let Ok(Some(path)) =
                api::call::<Option<String>>("pick_file", json!({ "kind": "installer" })).await
            else {
                importing.try_set(false);
                return;
            };
            if !c.saved().await {
                importing.try_set(false);
                return;
            }
            let name = c.package_name();
            let r = api::call::<Vec<String>>(
                "import_variant",
                json!({ "project_dir": dir.clone(), "installer": path.clone() }),
            )
            .await;
            importing.try_set(false);
            match r {
                Ok(changes) => {
                    c.note(format!(
                        "Imported {} into {name} as a variant: {}",
                        super::file_name(&path),
                        changes.join("; ")
                    ));
                    if c.project_dir().as_deref() == Some(dir.as_str()) {
                        c.reload();
                    }
                }
                Err(e) => c.fail(e),
            }
        });
    };
    let add = move |_| {
        c.edit(|p| {
            let n = p.variants.len() + 1;
            p.variants.push(Variant {
                name: format!("Variant {n}"),
                ..Default::default()
            });
        });
    };
    let row = move |v: usize| {
        let name = Memo::new(move |_| variant(c, v, |x| x.name.clone()).unwrap_or_default());
        let arch = move || {
            variant(c, v, |x| x.arch.map(|a| tag(&a)))
                .flatten()
                .unwrap_or_default()
        };
        let remove = move |_| {
            let n = name.get_untracked();
            // Steps that name it keep the name, so they do not start running everywhere;
            // validation points at them.
            let steps = c.project.with_untracked(|p| {
                p.as_ref().map_or(0, |p| {
                    DeploymentKind::ALL
                        .iter()
                        .flat_map(|k| p.actions(*k))
                        .filter(|a| {
                            a.variant
                                .as_deref()
                                .is_some_and(|s| s.trim().eq_ignore_ascii_case(n.trim()))
                        })
                        .count()
                })
            });
            let what = if steps == 0 {
                format!("Variant {n} removed")
            } else {
                format!("Variant {n} removed; {steps} step(s) still name it")
            };
            c.remove(what, |p| {
                if v < p.variants.len() {
                    p.variants.remove(v);
                }
            });
        };
        view! {
            <div data-key=format!("variants[{v}]") style="margin-top:14px;padding-top:12px;border-top:1px solid var(--line)">
                <h4 style="display:flex;align-items:center;gap:8px;margin:0 0 8px">{move || format!("Variant {}", name.get())}<span class="spacer" style="flex:1"></span>
                    <button aria-label="Remove this variant" class="btn small" type="button" prop:disabled=move || c.read_only() on:click=remove>"Remove"</button>
                </h4>
                <div class="grid">
                    <div class="field" data-key=format!("variants[{v}].name")>
                        <label>"Name"</label>
                        <input type="text" aria-label="Variant name"
                            prop:value=move || name.get()
                            prop:readOnly=move || c.read_only()
                            on:input=move |ev| rename(c, v, event_target_value(&ev)) />
                    </div>
                    <div class="field" data-key=format!("variants[{v}].arch")>
                        <label>"Architecture"</label>
                        <select aria-label="Architecture" prop:disabled=move || c.read_only()
                            prop:value=arch
                            on:change=move |ev| {
                                let s = event_target_value(&ev);
                                edit_variant(c, v, "arch", |x| x.arch = untag::<VariantArch>(&s));
                            }>
                            {ARCHES.iter().map(|(val, l)| {
                                let val = *val;
                                view! { <option value=val prop:selected=move || arch() == val>{*l}</option> }
                            }).collect_view()}
                        </select>
                    </div>
                    <div class="field" data-key=format!("variants[{v}].language")>
                        <label>"Windows display language"</label>
                        <input type="text" class="mono" aria-label="Windows display language" placeholder="SV" maxlength="8"
                            prop:value=move || variant(c, v, |x| x.language.clone()).flatten().unwrap_or_default()
                            prop:readOnly=move || c.read_only()
                            on:input=move |ev| {
                                let s = event_target_value(&ev);
                                edit_variant(c, v, "language", |x| x.language = (!s.trim().is_empty()).then_some(s));
                            } />
                    </div>
                </div>
                <p class="note">{move || format!("Applies on {}.", variant(c, v, Variant::describe).unwrap_or_default())}</p>
            </div>
        }
    };
    view! {
        <section class="group" data-key="variants">
            <h3>"Variants"</h3>
            <Show when=move || count.get() == 0>
                <p class="note">"One package can carry an installer per architecture or Windows display language. Each is a variant: a step or detection rule that belongs to one is used only on the computers it applies to."</p>
            </Show>
            <For each=move || 0..count.get() key=|v| *v children=row />
            <div class="row-actions">
                <button class="btn" type="button" prop:disabled=move || c.read_only() || importing.get() on:click=import>
                    {move || if importing.get() { "Importing…" } else { "Import installer as variant…" }}</button>
                <button class="btn" type="button" prop:disabled=move || c.read_only() on:click=add>"+ Variant"</button>
            </div>
        </section>
    }
}
