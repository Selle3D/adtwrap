//! Global settings (`%APPDATA%\adtwrap\settings.toml`) and the company list.

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use crate::api;
use crate::dto::Settings;
use crate::state::{Modal, ctx};

#[component]
pub fn SettingsView() -> impl IntoView {
    let c = ctx();
    let s = move || c.settings().unwrap_or_default();
    let info = move |f: fn(&crate::dto::AppInfo) -> String| {
        c.info.with(|i| i.as_ref().map(f).unwrap_or_default())
    };
    let fetching = RwSignal::new(false);
    let set_sandbox = move |v: String| {
        let value = if v.trim().is_empty() {
            serde_json::Value::Null
        } else {
            v.trim().into()
        };
        c.patch_settings(json!({ "paths": { "sandbox": value } }));
    };

    let remove = move |name: String| {
        spawn_local(async move {
            match api::call::<Settings>("company_remove", json!({ "name": name })).await {
                Ok(s) => {
                    c.set_settings(s);
                    c.index.set(None);
                    c.load_index(false);
                }
                Err(e) => c.say(e),
            }
        });
    };
    let companies = move || {
        s().companies.into_iter().map(|co| {
            let (n1, n2) = (co.name.clone(), co.name.clone());
            let active = s().active_company.as_deref() == Some(co.name.as_str());
            view! {
                <tr>
                    <td><b>{co.name.clone()}</b>{active.then(|| view! { " " <span class="badge ok">"active"</span> })}</td>
                    <td class="mono">{co.root.clone()}</td>
                    <td style="white-space:nowrap">
                        <button class="btn small" type="button" on:click=move |_| c.modal.set(Modal::Company(Some(n1.clone())))>"Edit…"</button>
                        " "
                        <button class="btn small ghost" type="button" title="Forget the company; the folder is left alone"
                            on:click=move |_| remove(n2.clone())>"Remove"</button>
                    </td>
                </tr>
            }
        }).collect_view()
    };
    let feature = move |key: &'static str, label: &'static str, hint: &'static str| {
        let on = move || {
            let f = s().features;
            if key == "intune" { f.intune } else { f.sccm }
        };
        view! {
            <label class="toggle"><input type="checkbox" prop:checked=on
                on:change=move |ev| c.patch_settings(json!({ "features": { key: event_target_checked(&ev) } })) />
                <span>{label}<small>{hint}</small></span></label>
        }
    };
    let fetch = move |_| {
        fetching.set(true);
        spawn_local(async move {
            match api::call::<String>("acquire_toolkit", api::None {}).await {
                Ok(m) => {
                    c.say(m);
                    c.load_info();
                }
                Err(e) => c.say(e),
            }
            fetching.set(false);
        });
    };
    let versions = move || {
        let (cached, local) = c.info.with(|i| {
            i.as_ref()
                .map(|i| (i.psadt_cached.clone(), i.psadt_local.clone()))
                .unwrap_or_default()
        });
        let mut all: Vec<String> = cached.iter().chain(local.iter()).cloned().collect();
        let current = s().psadt.default_version;
        if !all.contains(&current) {
            all.push(current.clone());
        }
        all.sort();
        all.dedup();
        all.into_iter()
            .rev()
            .map(|v| {
                let mut tags = Vec::new();
                if local.contains(&v) {
                    tags.push("local module");
                }
                if cached.contains(&v) {
                    tags.push("cached");
                }
                let label = if tags.is_empty() {
                    v.clone()
                } else {
                    format!("{v} ({})", tags.join(", "))
                };
                view! { <option value=v.clone() selected=v == current>{label}</option> }
            })
            .collect_view()
    };
    let example = move || {
        s().package_pattern
            .replace("{vendor}", "Igor_Pavlov")
            .replace("{name}", "7-Zip")
            .replace("{version}", "24.09")
            .replace("{arch}", "x64")
            .replace("{lang}", "EN")
            .replace("{rev}", "01")
    };
    let source = move || s().psadt.source;
    let theme = move || s().appearance.theme;

    view! {
        <div class="view settings">
            <div class="wrap">
                <div class="panel-head" style="margin-bottom:14px"><h2>"Settings"</h2>
                    <p>"Stored in "<span class="mono">{move || info(|i| format!("{}\\settings.toml", i.settings_dir))}</span></p></div>
                {move || c.info.with(|i| i.as_ref().and_then(|i| i.settings_error.clone())).map(|e| view! {
                    <p class="err-text">{format!("settings.toml could not be read, so nothing is saved until it is fixed: {e}")}</p>
                })}

                <section class="group">
                    <h3>"Companies"</h3>
                    <div class="tablewrap"><table class="list">
                        <thead><tr><th>"Name"</th><th>"Root folder"</th><th></th></tr></thead>
                        <tbody>{companies}</tbody>
                    </table></div>
                    <div style="margin-top:10px"><button class="btn" type="button" on:click=move |_| c.modal.set(Modal::Company(None))>"+ Add company…"</button></div>
                </section>

                <section class="group">
                    <h3>"Deployment tools"</h3>
                    <div class="toggles">
                        {feature("intune", "Microsoft Intune", "Off hides the .intunewin output, Company Portal fields, tenant settings and publishing.")}
                        {feature("sccm", "Configuration Manager (SCCM)", "Off hides site settings, content share, DP groups and publishing.")}
                    </div>
                    <p class="hint" style="margin:10px 0 0">"The PSADT package and the detection script are built either way. With both off, the Publish step is hidden."</p>
                </section>

                <section class="group">
                    <h3>"Paths"</h3>
                    <div class="grid">
                        <div class="field"><label>"PSADT cache"</label>
                            <input type="text" class="mono" aria-label="PSADT cache" placeholder=move || info(|i| i.cache_dir.clone())
                                prop:value=move || s().paths.psadt_cache.unwrap_or_default()
                                on:change=move |ev| { let v = event_target_value(&ev); c.patch_settings(json!({ "paths": { "psadt_cache": if v.trim().is_empty() { serde_json::Value::Null } else { v.into() } } })) } /></div>
                        <div class="field" data-feature="intune"><label>"IntuneWinAppUtil.exe"</label>
                            <input type="text" class="mono" aria-label="IntuneWinAppUtil.exe"
                                prop:value=move || s().paths.intune_win_app_util.unwrap_or_default()
                                on:change=move |ev| { let v = event_target_value(&ev); c.patch_settings(json!({ "paths": { "intune_win_app_util": if v.trim().is_empty() { serde_json::Value::Null } else { v.into() } } })) } /></div>
                        <div class="field wide"><label>"Windows Sandbox work folder"</label>
                            <div style="display:flex;gap:8px">
                                <input type="text" class="mono" aria-label="Windows Sandbox work folder" style="flex:1"
                                    placeholder=move || info(|i| i.sandbox_default.clone())
                                    prop:value=move || s().paths.sandbox.unwrap_or_default()
                                    on:change=move |ev| { let v = event_target_value(&ev); set_sandbox(v) } />
                                <button class="btn" type="button" on:click=move |_| {
                                    spawn_local(async move {
                                        if let Ok(Some(p)) = api::call::<Option<String>>("pick_folder", api::None {}).await {
                                            set_sandbox(p);
                                        }
                                    });
                                }>"Browse…"</button>
                            </div>
                            <span class="inherit">"Each test run copies the package here. A local folder outside AppData: Windows Sandbox cannot map folders from AppData or a network share. Empty means the default shown."</span>
                        </div>
                        <div class="field"><label>"Windows Sandbox memory (MB)"</label>
                            <input type="number" min="2048" step="1024" aria-label="Windows Sandbox memory (MB)"
                                prop:value=move || s().sandbox.memory_mb.to_string()
                                on:change=move |ev| {
                                    if let Ok(mb) = event_target_value(&ev).trim().parse::<u32>() {
                                        c.patch_settings(json!({ "sandbox": { "memory_mb": mb.max(2048) } }));
                                    }
                                } />
                            <span class="inherit">"Windows Sandbox gives 4096 MB unless told otherwise. It always uses all of this computer's processors."</span>
                        </div>
                        <div class="field wide">
                            <label><input type="checkbox" aria-label="Turn off Smart App Control in Windows Sandbox"
                                prop:checked=move || s().sandbox.smart_app_control_off
                                on:change=move |ev| c.patch_settings(json!({ "sandbox": { "smart_app_control_off": event_target_checked(&ev) } })) />
                                " Turn off Smart App Control in Windows Sandbox"</label>
                            <span class="inherit">"In a new sandbox Smart App Control checks every unsigned installer with the cloud first, which makes each MSI wait about two minutes without network. Managed computers usually have it off. Only the sandbox is changed, never this computer."</span>
                        </div>
                    </div>
                </section>

                <section class="group">
                    <h3>"PSAppDeployToolkit"</h3>
                    <div class="grid">
                        <div class="field"><label>"Source"</label>
                            <select aria-label="Source" on:change=move |ev| c.patch_settings(json!({ "psadt": { "source": event_target_value(&ev) } }))>
                                <option value="auto" selected=move || source() == "auto">"Auto: cache, local module, then verified download"</option>
                                <option value="local-module" selected=move || source() == "local-module">"Local module only (offline)"</option>
                                <option value="download" selected=move || source() == "download">"Verified download"</option>
                            </select></div>
                        <div class="field"><label>"Default version"</label>
                            <select aria-label="Default version" on:change=move |ev| c.patch_settings(json!({ "psadt": { "default_version": event_target_value(&ev) } }))>
                                {versions}
                            </select></div>
                    </div>
                    <div class="toggles" style="margin-top:12px">
                        <label class="toggle"><input type="checkbox" prop:checked=move || s().psadt.check_for_updates
                            on:change=move |ev| c.patch_settings(json!({ "psadt": { "check_for_updates": event_target_checked(&ev) } })) />
                            <span>"Check for new releases"<small>"Only when the network is available; never blocks a build."</small></span></label>
                    </div>
                    <div class="row-actions">
                        <button class="btn small" type="button" prop:disabled=fetching on:click=fetch>
                            {move || if fetching.get() { "Fetching…" } else { "Fetch the default version now" }}</button>
                        <span class="hint">{move || info(|i| format!("Cache: {}", i.cache_dir))}</span>
                    </div>
                </section>

                <section class="group">
                    <h3>"Appearance"</h3>
                    <div class="grid">
                        <div class="field"><label>"Theme"</label>
                            <select aria-label="Theme" on:change=move |ev| c.patch_settings(json!({ "appearance": { "theme": event_target_value(&ev) } }))>
                                <option value="system" selected=move || theme() == "system">"System"</option>
                                <option value="light" selected=move || theme() == "light">"Light"</option>
                                <option value="dark" selected=move || theme() == "dark">"Dark"</option>
                            </select></div>
                    </div>
                </section>

                <section class="group">
                    <h3>"Package naming"</h3>
                    <div class="grid">
                        <div class="field wide"><label>"Pattern"</label>
                            <input type="text" class="mono" aria-label="Pattern" prop:value=move || s().package_pattern
                                on:change=move |ev| c.patch_settings(json!({ "package_pattern": event_target_value(&ev) })) /></div>
                    </div>
                    <p class="from-note" style="color:var(--muted);margin:8px 0 0">"Example: "<span class="mono">{example}</span></p>
                </section>
                <p class="hint">{move || info(|i| format!("adtwrap {} · {} on {}", i.version, i.user, i.machine))}</p>
            </div>
        </div>
    }
}
