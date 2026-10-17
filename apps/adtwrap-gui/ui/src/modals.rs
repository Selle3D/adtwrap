//! Dialogs: new package, new version, company, and the document viewer.

use adtwrap_types::Arch;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};

use crate::api;
use crate::dto::*;
use crate::md;
use crate::state::{Modal, ctx};
use crate::widgets::{bytes, tag, untag};

#[component]
pub fn Modals() -> impl IntoView {
    let c = ctx();
    move || match c.modal.get() {
        Modal::None => ().into_any(),
        Modal::NewPackage { installer, vendor } => new_package(installer, vendor).into_any(),
        Modal::NewVersion { project_dir, from } => new_version(project_dir, from).into_any(),
        Modal::Company(name) => company(name).into_any(),
        Modal::Doc(path) => doc(path).into_any(),
    }
}

/// For event handlers only: it looks the context up, and after an `.await` there is none
/// (the dialog stays open and the window stops answering). Async code closes with the
/// `Ctx` it captured: `c.modal.set(Modal::None)`.
fn close() {
    ctx().modal.set(Modal::None);
}

fn dialog(title: String, wide: bool, body: impl IntoView, footer: impl IntoView) -> impl IntoView {
    let label = title.clone();
    // A click on the backdrop itself closes the dialog, but only when the press started
    // there too: selecting text in a field and letting go over the backdrop is not one.
    let pressed_on_backdrop = StoredValue::new(false);
    view! {
        <div class="modal"
            on:mousedown=move |ev| pressed_on_backdrop.set_value(ev.target() == ev.current_target())
            on:click=move |ev| {
                if ev.target() == ev.current_target() && pressed_on_backdrop.get_value() { close() }
            }>
            <div class="dialog" class:wide=wide role="dialog" aria-modal="true" aria-label=label>
                <header><h2>{title}</h2><button class="btn ghost" type="button" aria-label="Close" on:click=|_| close()>"✕"</button></header>
                <div class="body">{body}</div>
                <footer>{footer}</footer>
            </div>
        </div>
    }
}

fn input(
    label: &'static str,
    sig: RwSignal<String>,
    from: Option<Signal<Option<String>>>,
) -> impl IntoView {
    let note = move || from.and_then(|f| f.get());
    view! {
        <div class="field">
            <label>{label}</label>
            <input type="text" aria-label=label class:from=move || note().is_some()
                prop:value=sig on:input=move |ev| sig.set(event_target_value(&ev)) />
            {move || note().map(|n| view! { <span class="from-note">{n}</span> })}
        </div>
    }
}

fn new_package(initial: Option<String>, start_vendor: Option<String>) -> impl IntoView {
    let c = ctx();
    let installer = RwSignal::new(initial.clone());
    let info = RwSignal::new(None::<InspectView>);
    let reading = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let (vendor, name, version, lang) = (
        RwSignal::new(start_vendor.unwrap_or_default()),
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
        RwSignal::new("EN".to_string()),
    );
    let arch = RwSignal::new(Arch::X64);
    let template = RwSignal::new(String::new());
    let templates = RwSignal::new(Vec::<String>::new());
    let default_template = RwSignal::new(None::<String>);
    let root = c
        .index
        .with_untracked(|i| i.as_ref().map(|i| i.root.clone()).unwrap_or_default());

    if let Some(company) = c.settings().and_then(|s| s.active_company) {
        spawn_local(async move {
            if let Ok(v) = api::call::<CompanyView>("company_get", json!({ "name": company })).await
            {
                default_template.set(
                    v.config
                        .get("default_template")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                );
                templates.set(v.templates);
            }
        });
    }

    let read = move |path: String| {
        reading.set(true);
        error.set(None);
        spawn_local(async move {
            match api::call::<InspectView>("inspect", json!({ "path": path })).await {
                Ok(v) => {
                    vendor.set(v.vendor.clone());
                    name.set(v.name.clone());
                    version.set(v.version.clone());
                    lang.set(v.lang.clone());
                    arch.set(v.arch);
                    info.set(Some(v));
                }
                Err(e) => {
                    info.set(None);
                    error.set(Some(e));
                }
            }
            reading.set(false);
        });
    };
    if let Some(p) = initial {
        read(p);
    }
    let choose = move |_| {
        spawn_local(async move {
            if let Ok(Some(p)) =
                api::call::<Option<String>>("pick_file", json!({ "kind": "installer" })).await
            {
                installer.set(Some(p.clone()));
                read(p);
            }
        });
    };
    let prov = move |field: &'static str| {
        Signal::derive(move || {
            info.with(|i| {
                i.as_ref()
                    .and_then(|i| i.provenance.get(field).map(|s| format!("from {s}")))
            })
        })
    };
    let dest = move || {
        format!(
            "{root}\\\n└── {}\\\n    └── {}\\\n        └── {}\\\n            ├── Documentation\\\n            ├── Project\\\n            └── Release\\",
            vendor.get(),
            name.get(),
            version.get()
        )
    };
    let create = move |_| {
        busy.set(true);
        error.set(None);
        let req = NewReq {
            installer: installer.get_untracked(),
            vendor: vendor.get_untracked(),
            name: name.get_untracked(),
            version: version.get_untracked(),
            arch: arch.get_untracked(),
            lang: lang.get_untracked(),
            template: Some(template.get_untracked()).filter(|t| !t.is_empty()),
        };
        spawn_local(async move {
            match api::call::<NewPackage>("new_package", json!({ "req": req })).await {
                Ok(p) => {
                    c.modal.set(Modal::None);
                    if !p.notes.is_empty() {
                        c.say(p.notes.join(" "));
                    }
                    c.load_index(true);
                    c.selected
                        .set(Some((p.vendor.clone(), p.app.clone(), p.version.clone())));
                    c.open_package(p.project_dir, "normal");
                }
                Err(e) => error.set(Some(e)),
            }
            busy.set(false);
        });
    };

    let file = move || {
        if reading.get() {
            return view! { <div><div class="file">"Reading the installer…"</div></div> }
                .into_any();
        }
        match info.get() {
            Some(v) => {
                let signed = v.info.signature.as_ref().map(|s| {
                    if s.valid { format!("signed by {}", s.signer.clone().unwrap_or_default()) } else { format!("signature: {}", s.status) }
                }).unwrap_or_else(|| "not signed".into());
                let kind = if v.info.kind == "msi" { "Windows Installer".to_string() } else {
                    v.info.framework.as_ref().and_then(|f| f.get("name")).and_then(Value::as_str).unwrap_or("EXE").to_string()
                };
                view! {
                    <div style="display:flex;gap:12px;align-items:center">
                        {crate::widgets::app_icon(v.icon.clone(), v.name.clone(), "md")}
                        <div><div class="file">{v.info.file_name.clone()}</div>
                        <div class="hint">{format!("{kind} · {} · {signed}", bytes(v.info.size))}</div></div>
                    </div>
                }.into_any()
            }
            None => view! { <div><div class="file">"No installer"</div><div class="hint">"Drop an MSI or EXE on the window, or choose one. You can also start empty."</div></div> }.into_any(),
        }
    };
    let notes = move || {
        info.with(|i| {
            i.as_ref().map(|i| {
                let mut all = i.info.notes.clone();
                if !i.missing.is_empty() {
                    all.push(format!("Not in the installer: {}", i.missing.join(", ")));
                }
                all.into_iter()
                    .map(|n| view! { <li>{n}</li> })
                    .collect_view()
            })
        })
    };

    let body = view! {
        <div class="drop">
            {file}
            <span class="spacer"></span>
            <button class="btn" type="button" on:click=choose>"Choose installer…"</button>
        </div>
        <ul class="hint" style="margin:8px 0 0">{notes}</ul>
        <div class="grid" style="margin-top:16px">
            {input("Vendor", vendor, Some(prov("vendor")))}
            {input("Application", name, Some(prov("name")))}
            {input("Version", version, Some(prov("version")))}
            <div class="field"><label>"Architecture"</label>
                <select aria-label="Architecture" on:change=move |ev| { if let Some(a) = untag::<Arch>(&event_target_value(&ev)) { arch.set(a) } }>
                    {["x64", "x86", "arm64"].into_iter().map(|a| view! { <option value=a selected=move || tag(&arch.get()) == a>{a}</option> }).collect_view()}
                </select>
                {move || prov("arch").get().map(|n| view! { <span class="from-note">{n}</span> })}
            </div>
            {input("Language", lang, None)}
            <div class="field"><label>"Template"</label>
                <select aria-label="Template" on:change=move |ev| template.set(event_target_value(&ev))>
                    <option value="" selected=true>{move || format!("{} (company default)", default_template.get().unwrap_or_else(|| "builtin".into()))}</option>
                    <option value="builtin">"builtin"</option>
                    {move || templates.get().into_iter().map(|t| { let v = t.clone(); view! { <option value=v>{t}</option> } }).collect_view()}
                </select></div>
        </div>
        <div class="dest">{dest}</div>
        {move || error.get().map(|e| view! { <p class="err-text">{e}</p> })}
    };
    let footer = view! {
        <span class="hint">"Install and uninstall steps, processes to close and a detection rule are filled in from the installer."</span>
        <button class="btn" type="button" on:click=|_| close()>"Cancel"</button>
        <button class="btn primary" type="button" prop:disabled=move || busy.get() || reading.get() on:click=create>"Create package"</button>
    };
    dialog("New package".into(), false, body, footer)
}

fn new_version(project_dir: String, from: String) -> impl IntoView {
    let c = ctx();
    let version = RwSignal::new(String::new());
    let installer = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let choose = move |_| {
        spawn_local(async move {
            if let Ok(Some(p)) =
                api::call::<Option<String>>("pick_file", json!({ "kind": "installer" })).await
            {
                if let Ok(v) =
                    api::call::<InspectView>("inspect", json!({ "path": p.clone() })).await
                    && version.get_untracked().is_empty()
                {
                    version.set(v.version);
                }
                installer.set(Some(p));
            }
        });
    };
    let dir = StoredValue::new(project_dir);
    let create = move |_| {
        busy.set(true);
        spawn_local(async move {
            match api::call::<(String, Vec<String>)>(
                "new_version",
                json!({ "project_dir": dir.get_value(), "version": version.get_untracked(), "installer": installer.get_untracked() }),
            )
            .await
            {
                Ok((next, notes)) => {
                    c.modal.set(Modal::None);
                    c.say(notes.join("; "));
                    c.load_index(true);
                    c.open_package(next, "normal");
                }
                Err(e) => error.set(Some(e)),
            }
            busy.set(false);
        });
    };
    let body = view! {
        <p class="hint" style="margin:0 0 12px">{format!("Copies the project of {from} with its notes and changelog. The steps stay; installer media are not copied.")}</p>
        <div class="grid">
            {input("New version", version, None)}
            <div class="field"><label>"New installer (optional)"</label>
                <div style="display:flex;gap:8px;align-items:center">
                    <button class="btn small" type="button" on:click=choose>"Choose…"</button>
                    <span class="mono hint">{move || installer.get().unwrap_or_default()}</span>
                </div></div>
        </div>
        {move || error.get().map(|e| view! { <p class="err-text">{e}</p> })}
    };
    let footer = view! {
        <span class="hint"></span>
        <button class="btn" type="button" on:click=|_| close()>"Cancel"</button>
        <button class="btn primary" type="button" prop:disabled=move || busy.get() || version.get().trim().is_empty() on:click=create>"Create version"</button>
    };
    dialog("New version".into(), false, body, footer)
}

/// Company fields as (path in company.toml, label, monospace).
const COMPANY_FIELDS: &[(&str, &str, bool)] = &[
    ("company_name", "CompanyName in dialogs", false),
    ("branding.icon", "Icon (relative to .adtwrap)", true),
    ("branding.icon_dark", "Dark mode icon", true),
    ("branding.banner", "Banner (Classic, 900×125)", true),
    ("branding.accent_color", "Fluent accent colour", true),
    ("intune.tenant_id", "Tenant ID", true),
    ("intune.client_id", "App registration (client ID)", true),
    ("sccm.site_server", "Site server", true),
    ("sccm.site_code", "Site code", true),
    ("sccm.content_share", "Content source share", true),
    ("signing.thumbprint", "Thumbprint", true),
    ("signing.pfx_path", "PFX file", true),
    ("signing.timestamp_server", "Timestamp server", true),
    (
        "signing.trusted_signing_account",
        "Trusted Signing account",
        true,
    ),
];

fn get_path(v: &Value, path: &str) -> String {
    path.split('.')
        .try_fold(v, |v, k| v.get(k))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn put_path(patch: &mut Value, path: &str, value: Value) {
    let mut cur = patch;
    let parts: Vec<&str> = path.split('.').collect();
    for (i, k) in parts.iter().enumerate() {
        if i + 1 == parts.len() {
            cur[*k] = value;
            return;
        }
        if !cur.get(*k).is_some_and(Value::is_object) {
            cur[*k] = json!({});
        }
        cur = &mut cur[*k];
    }
}

fn company(name: Option<String>) -> impl IntoView {
    let c = ctx();
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    match name {
        None => {
            let (n, root) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
            let browse = move |_| {
                spawn_local(async move {
                    if let Ok(Some(p)) =
                        api::call::<Option<String>>("pick_folder", api::None {}).await
                    {
                        root.set(p);
                    }
                });
            };
            let add = move |_| {
                busy.set(true);
                spawn_local(async move {
                    match api::call::<Settings>(
                        "company_add",
                        json!({ "name": n.get_untracked(), "root": root.get_untracked() }),
                    )
                    .await
                    {
                        Ok(s) => {
                            c.set_settings(s);
                            c.modal.set(Modal::None);
                            c.load_index(false);
                        }
                        Err(e) => error.set(Some(e)),
                    }
                    busy.set(false);
                });
            };
            let body = view! {
                <p class="hint" style="margin:0 0 12px">"A company is a folder. adtwrap keeps its settings in "<span class="mono">".adtwrap\\company.toml"</span>" inside it, so they travel with the folder, and creates the folder if it does not exist."</p>
                <div class="grid">
                    {input("Name", n, None)}
                    <div class="field wide"><label>"Root folder"</label>
                        <div style="display:flex;gap:8px">
                            <input type="text" class="mono" aria-label="Root folder" style="flex:1" placeholder="\\\\server\\Packaging\\Contoso"
                                prop:value=root on:input=move |ev| root.set(event_target_value(&ev)) />
                            <button class="btn" type="button" on:click=browse>"Browse…"</button>
                        </div></div>
                </div>
                {move || error.get().map(|e| view! { <p class="err-text">{e}</p> })}
            };
            let footer = view! {
                <span class="hint"></span>
                <button class="btn" type="button" on:click=|_| close()>"Cancel"</button>
                <button class="btn primary" type="button" prop:disabled=move || busy.get() on:click=add>"Add company"</button>
            };
            dialog("Add company".into(), false, body, footer).into_any()
        }
        Some(name) => {
            let loaded = RwSignal::new(None::<CompanyView>);
            let values: Vec<RwSignal<String>> = COMPANY_FIELDS
                .iter()
                .map(|_| RwSignal::new(String::new()))
                .collect();
            let values = StoredValue::new(values);
            let template = RwSignal::new(String::new());
            let dp = RwSignal::new(String::new());
            let method = RwSignal::new("none".to_string());
            let n2 = name.clone();
            spawn_local(async move {
                match api::call::<CompanyView>("company_get", json!({ "name": n2 })).await {
                    Ok(v) => {
                        values.with_value(|vals| {
                            for ((path, _, _), sig) in COMPANY_FIELDS.iter().zip(vals) {
                                sig.set(get_path(&v.config, path));
                            }
                        });
                        template.set(get_path(&v.config, "default_template"));
                        method.set(match get_path(&v.config, "signing.method") {
                            m if m.is_empty() => "none".into(),
                            m => m,
                        });
                        dp.set(
                            v.config
                                .pointer("/sccm/dp_groups")
                                .and_then(Value::as_array)
                                .map(|a| {
                                    a.iter()
                                        .filter_map(Value::as_str)
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                })
                                .unwrap_or_default(),
                        );
                        loaded.set(Some(v));
                    }
                    Err(e) => error.set(Some(e)),
                }
            });
            let field = move |i: usize| {
                let (_, label, mono) = COMPANY_FIELDS[i];
                let sig = values.with_value(|v| v[i]);
                view! {
                    <div class="field"><label>{label}</label>
                        <input type="text" class:mono=mono aria-label=label prop:value=sig on:input=move |ev| sig.set(event_target_value(&ev)) /></div>
                }
            };
            let section = move |title: &'static str,
                                prefix: &'static str,
                                feature: Option<&'static str>| {
                let idx: Vec<usize> = COMPANY_FIELDS
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| f.0.starts_with(prefix))
                    .map(|(i, _)| i)
                    .collect();
                view! {
                    <section class="group" data-feature=feature><h3>{title}</h3>
                        <div class="grid">{idx.into_iter().map(field).collect_view()}
                            {(prefix == "sccm").then(|| view! {
                                <div class="field"><label>"DP groups"</label>
                                    <input type="text" aria-label="DP groups" prop:value=dp on:input=move |ev| dp.set(event_target_value(&ev)) /></div>
                            })}
                            {(prefix == "signing").then(|| view! {
                                <div class="field"><label>"Method"</label>
                                    <select aria-label="Method" on:change=move |ev| method.set(event_target_value(&ev))>
                                        {[("none", "Not signed"), ("thumbprint", "Certificate thumbprint"), ("pfx", "PFX file"), ("trusted-signing", "Azure Trusted Signing (not yet)")]
                                            .into_iter().map(|(v, l)| view! { <option value=v selected=move || method.get() == v>{l}</option> }).collect_view()}
                                    </select></div>
                            })}
                        </div>
                    </section>
                }
            };
            let n3 = name.clone();
            let pfx_name = StoredValue::new(name.clone());
            let save = move |_| {
                let mut patch = json!({});
                values.with_value(|vals| {
                    for ((path, _, _), sig) in COMPANY_FIELDS.iter().zip(vals) {
                        let v = sig.get_untracked();
                        put_path(
                            &mut patch,
                            path,
                            if v.trim().is_empty() {
                                Value::Null
                            } else {
                                v.trim().into()
                            },
                        );
                    }
                });
                let t = template.get_untracked();
                put_path(
                    &mut patch,
                    "default_template",
                    if t.is_empty() || t == "builtin" {
                        Value::Null
                    } else {
                        t.into()
                    },
                );
                put_path(&mut patch, "signing.method", method.get_untracked().into());
                let groups: Vec<String> = dp
                    .get_untracked()
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                put_path(&mut patch, "sccm.dp_groups", json!(groups));
                let name = n3.clone();
                busy.set(true);
                spawn_local(async move {
                    match api::call::<CompanyView>(
                        "company_save",
                        json!({ "name": name, "patch": patch }),
                    )
                    .await
                    {
                        Ok(_) => {
                            c.modal.set(Modal::None);
                            c.say("Company saved");
                        }
                        Err(e) => error.set(Some(e)),
                    }
                    busy.set(false);
                });
            };
            let body = view! {
                <p class="hint" style="margin:0 0 12px">"Saved in "<span class="mono">{move || loaded.with(|l| l.as_ref().map(|l| format!("{}\\.adtwrap\\company.toml", l.root)))}</span>". Passwords and tokens are never stored here."</p>
                <section class="group"><h3>"General"</h3><div class="grid">
                    {field(0)}
                    <div class="field"><label>"Default template"</label>
                        <select aria-label="Default template" on:change=move |ev| template.set(event_target_value(&ev))>
                            <option value="builtin" selected=move || template.get().is_empty()>"builtin"</option>
                            {move || loaded.with(|l| l.as_ref().map(|l| l.templates.clone()).unwrap_or_default()).into_iter().map(|t| {
                                let t2 = t.clone();
                                let v = t.clone(); view! { <option value=v selected=move || template.get() == t2>{t}</option> }
                            }).collect_view()}
                        </select></div>
                </div></section>
                {section("Branding", "branding.", None)}
                {section("Intune", "intune.", Some("intune"))}
                {section("Configuration Manager", "sccm.", Some("sccm"))}
                {section("Code signing", "signing.", None)}
                <Show when=move || method.get() == "pfx">
                    {move || pfx_password(pfx_name.get_value(), loaded)}
                </Show>
                {move || error.get().map(|e| view! { <p class="err-text">{e}</p> })}
            };
            let footer = view! {
                <span class="hint">"Publishing and signing settings are used by later releases; they can be filled in now."</span>
                <button class="btn" type="button" on:click=|_| close()>"Cancel"</button>
                <button class="btn primary" type="button" prop:disabled=move || busy.get() on:click=save>"Save"</button>
            };
            dialog(format!("Company: {name}"), false, body, footer).into_any()
        }
    }
}

fn doc(path: String) -> impl IntoView {
    let c = ctx();
    let view_ = RwSignal::new(None::<Result<DocView, String>>);
    let p = path.clone();
    spawn_local(async move {
        view_.set(Some(
            api::call::<DocView>("read_doc", json!({ "path": p })).await,
        ));
    });
    let title = path.rsplit('\\').next().unwrap_or(&path).to_string();
    let body = move || match view_.get() {
        None => view! { <p class="hint">"Loading…"</p> }.into_any(),
        Some(Err(e)) => view! { <p class="err-text">{e}</p> }.into_any(),
        Some(Ok(d)) => {
            if let Some(img) = d.image.clone() {
                view! { <figure class="shot"><img src=img alt=d.name.clone() style="max-width:100%" /><figcaption>{d.name.clone()}</figcaption></figure> }.into_any()
            } else if let Some(t) = d.text.clone() {
                if d.name.to_ascii_lowercase().ends_with(".md") {
                    view! { <div class="md-out doc" on:click=|ev: leptos::ev::MouseEvent| ev.prevent_default() inner_html=md::to_html(&t)></div> }.into_any()
                } else {
                    view! { <pre class="out-tree">{t}</pre> }.into_any()
                }
            } else {
                view! { <p class="hint">{format!("{} ({}) cannot be shown here.", d.name, bytes(d.size))}</p> }.into_any()
            }
        }
    };
    let (p1, p2) = (path.clone(), path.clone());
    let footer = view! {
        <span class="hint">"Generated files are rewritten at every build; edit NOTES.md in the Documentation step."</span>
        <button class="btn" type="button" on:click=move |_| {
            let p = p1.clone();
            spawn_local(async move { if let Err(e) = api::run("open_default", json!({ "path": p })).await { c.say(e) } });
        }>"Open in default app"</button>
        <button class="btn" type="button" on:click=move |_| {
            let p = p2.clone();
            spawn_local(async move { if let Err(e) = api::run("show_in_explorer", json!({ "path": p })).await { c.say(e) } });
        }>"Show in Explorer"</button>
    };
    dialog(title, true, body, footer)
}

/// The PFX password goes straight to Windows Credential Manager; it is never shown again.
fn pfx_password(company: String, loaded: RwSignal<Option<CompanyView>>) -> impl IntoView {
    let c = ctx();
    let pw = RwSignal::new(String::new());
    let company = StoredValue::new(company);
    let store = move |password: Option<String>| {
        let name = company.get_value();
        spawn_local(async move {
            let clearing = password.is_none();
            match api::run(
                "pfx_password",
                json!({ "name": name, "password": password }),
            )
            .await
            {
                Ok(()) => {
                    pw.set(String::new());
                    loaded.update(|l| {
                        if let Some(l) = l {
                            l.pfx_password_set = !clearing
                        }
                    });
                    c.say(if clearing {
                        "PFX password removed"
                    } else {
                        "PFX password stored in Credential Manager"
                    });
                }
                Err(e) => c.say(e),
            }
        });
    };
    let set = move || loaded.with(|l| l.as_ref().is_some_and(|l| l.pfx_password_set));
    view! {
        <section class="group"><h3>"PFX password"</h3>
            <p class="hint" style="margin:0 0 8px">{move || if set() {
                "A password is stored in Windows Credential Manager for this company."
            } else {
                "No password is stored yet. It is kept in Windows Credential Manager, never in company.toml."
            }}</p>
            <div style="display:flex;gap:8px;flex-wrap:wrap">
                <input type="password" aria-label="PFX password" autocomplete="off" style="flex:1;min-width:200px"
                    prop:value=pw on:input=move |ev| pw.set(event_target_value(&ev)) />
                <button class="btn small" type="button" prop:disabled=move || pw.get().is_empty()
                    on:click=move |_| store(Some(pw.get_untracked()))>"Store"</button>
                <button class="btn small ghost" type="button" prop:disabled=move || !set()
                    on:click=move |_| store(None)>"Remove"</button>
            </div>
        </section>
    }
}
