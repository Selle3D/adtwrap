//! Settings, in tabs: the app, the active company, templates, testing, the toolkit and
//! publishing.
//!
//! Personal settings are kept in `%APPDATA%\adtwrap\settings.toml`, company ones in
//! `<root>\.adtwrap\company.toml`; both are saved as each field is left.

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};

use crate::api;
use crate::dto::{CompanyView, Settings};
use crate::state::{Ctx, Modal, ctx};
use crate::steps::{TEST_CHECKS, TEST_SEQUENCES};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    App,
    Company,
    Templates,
    Test,
    Toolkit,
    Publishing,
}

impl Tab {
    const ALL: [Tab; 6] = [
        Tab::App,
        Tab::Company,
        Tab::Templates,
        Tab::Test,
        Tab::Toolkit,
        Tab::Publishing,
    ];

    fn title(self) -> &'static str {
        match self {
            Tab::App => "App",
            Tab::Company => "Company",
            Tab::Templates => "Templates",
            Tab::Test => "Test and sandbox",
            Tab::Toolkit => "Toolkit",
            Tab::Publishing => "Publishing",
        }
    }
}

/// The active company's settings, for the tabs that show them. Async code reaches the
/// window through `c`: after an `.await` there is no context to look up.
#[derive(Clone, Copy)]
struct Co {
    c: Ctx,
    view: RwSignal<Option<CompanyView>>,
    error: RwSignal<Option<String>>,
    /// The patterns of `.adtwrap\footprint-ignore.txt`.
    ignore: RwSignal<Vec<String>>,
}

impl Co {
    fn loaded(&self) -> bool {
        self.view.with(Option::is_some)
    }

    /// The value at `path` (`branding.icon`) in company.toml, tracked.
    fn value(&self, path: &str) -> Option<Value> {
        self.view
            .with(|v| v.as_ref().and_then(|v| at(&v.config, path).cloned()))
    }

    fn text(&self, path: &str) -> String {
        self.value(path)
            .as_ref()
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    /// Writes `patch` into company.toml (`null` removes a key).
    fn save(self, patch: Value) {
        let Some(name) = self
            .view
            .with_untracked(|v| v.as_ref().map(|v| v.name.clone()))
        else {
            return;
        };
        spawn_local(async move {
            match api::call::<CompanyView>("company_save", json!({ "name": name, "patch": patch }))
                .await
            {
                Ok(v) => {
                    self.view.set(Some(v));
                }
                Err(e) => self.c.say(e),
            }
        });
    }

    /// Rewrites the footprint ignore list.
    fn save_ignore(self, patterns: Vec<String>) {
        let Some(name) = self
            .view
            .with_untracked(|v| v.as_ref().map(|v| v.name.clone()))
        else {
            return;
        };
        spawn_local(async move {
            match api::call::<Vec<String>>(
                "company_ignore_set",
                json!({ "name": name, "patterns": patterns }),
            )
            .await
            {
                Ok(kept) => self.ignore.set(kept),
                Err(e) => self.c.say(e),
            }
        });
    }
}

fn at<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(v, |v, k| v.get(k))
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

/// A patch that sets `path` to `value`.
fn patch_at(path: &str, value: Value) -> Value {
    let mut patch = json!({});
    put_path(&mut patch, path, value);
    patch
}

/// Trimmed text, or `null` (unset) when empty.
fn text_or_null(v: &str) -> Value {
    let t = v.trim();
    if t.is_empty() { Value::Null } else { t.into() }
}

#[component]
pub fn SettingsView() -> impl IntoView {
    let c = ctx();
    let info = move |f: fn(&crate::dto::AppInfo) -> String| {
        c.info.with(|i| i.as_ref().map(f).unwrap_or_default())
    };
    let co = Co {
        c,
        view: RwSignal::new(None),
        error: RwSignal::new(None),
        ignore: RwSignal::new(Vec::new()),
    };
    // The active company is loaded again when another one becomes active.
    let active = Memo::new(move |_| {
        c.info
            .with(|i| i.as_ref().and_then(|i| i.settings.active_company.clone()))
    });
    Effect::new(move |_| {
        let name = active.get();
        co.view.set(None);
        co.error.set(None);
        co.ignore.set(Vec::new());
        if let Some(name) = name {
            spawn_local(async move {
                match api::call::<CompanyView>("company_get", json!({ "name": name.clone() })).await
                {
                    Ok(v) => co.view.set(Some(v)),
                    Err(e) => co.error.set(Some(e)),
                }
                if let Ok(list) =
                    api::call::<Vec<String>>("company_ignore_get", json!({ "name": name })).await
                {
                    co.ignore.set(list);
                }
            });
        }
    });
    let tab = c.settings_tab;

    view! {
        <div class="view settings">
            <div class="wrap">
                <div class="panel-head" style="margin-bottom:10px"><h2>"Settings"</h2>
                    <p>"Yours in "<span class="mono">{move || info(|i| format!("{}\\settings.toml", i.settings_dir))}</span>
                        "; the company's in "<span class="mono">".adtwrap\\company.toml"</span>" in its folder."</p></div>
                {move || c.info.with(|i| i.as_ref().and_then(|i| i.settings_error.clone())).map(|e| view! {
                    <p class="err-text">{format!("settings.toml could not be read, so nothing is saved until it is fixed: {e}")}</p>
                })}
                <div class="tabs" role="tablist" aria-label="Settings">
                    {Tab::ALL.into_iter().map(|t| view! {
                        <button type="button" role="tab" aria-selected=move || (tab.get() == t).to_string()
                            on:click=move |_| tab.set(t)>{t.title()}</button>
                    }).collect_view()}
                </div>
                <div role="tabpanel" aria-label=move || tab.get().title()>
                    {move || match tab.get() {
                        Tab::App => app_tab().into_any(),
                        Tab::Company => company_tab(co).into_any(),
                        Tab::Templates => crate::templates::tab(co.view, co.error).into_any(),
                        Tab::Test => test_tab().into_any(),
                        Tab::Toolkit => toolkit_tab().into_any(),
                        Tab::Publishing => publishing_tab(co).into_any(),
                    }}
                </div>
                <p class="hint">{move || info(|i| format!("adtwrap {} · {} on {}", i.version, i.user, i.machine))}</p>
            </div>
        </div>
    }
}

fn settings(c: Ctx) -> Settings {
    c.settings().unwrap_or_default()
}

/// A personal default for new packages (`[package_defaults]` in settings.toml), as text.
fn personal_text(c: Ctx, key: &str) -> String {
    c.info
        .with(|i| {
            i.as_ref().and_then(|i| {
                i.settings
                    .package_defaults
                    .get(key)
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
        })
        .unwrap_or_default()
}

// ------------------------------------------------------------------------------ App

fn app_tab() -> impl IntoView {
    let c = ctx();
    let s = move || settings(c);
    let user = move || {
        c.info
            .with(|i| i.as_ref().map(|i| i.user.clone()).unwrap_or_default())
    };
    let example = move || {
        let lang = Some(personal_text(c, "lang"))
            .filter(|l| !l.trim().is_empty())
            .unwrap_or_else(|| "EN".into());
        s().package_pattern
            .replace("{vendor}", "Igor_Pavlov")
            .replace("{name}", "7-Zip")
            .replace("{version}", "24.09")
            .replace("{arch}", "x64")
            .replace("{lang}", &lang)
            .replace("{rev}", "01")
    };
    let theme = move || s().appearance.theme;
    let personal = move |key: &'static str, label: &'static str, placeholder: Signal<String>| {
        view! {
            <div class="field"><label>{label}</label>
                <input type="text" aria-label=label placeholder=placeholder
                    prop:value=move || personal_text(c, key)
                    on:change=move |ev| c.patch_settings(json!({ "package_defaults": { key: text_or_null(&event_target_value(&ev)) } })) />
            </div>
        }
    };
    view! {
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
            <h3>"Starting"</h3>
            <label class="toggle"><input type="checkbox" prop:checked=move || s().startup.reopen_last
                on:change=move |ev| c.patch_settings(json!({ "startup": { "reopen_last": event_target_checked(&ev) } })) />
                <span>"Open the last package again"<small>"On start, the package that was open when adtwrap closed opens on the step it was on. A package you closed yourself is not reopened."</small></span></label>
        </section>
        <section class="group">
            <h3>"New packages"</h3>
            <div class="grid">
                {personal("author", "Author", Signal::derive(move || format!("Built-in: {}", user())))}
                {personal("lang", "Language", Signal::derive(|| "Built-in: EN".to_string()))}
            </div>
            <p class="note">"Used for packages you create. A template that sets them wins over these."</p>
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
    }
}

// ------------------------------------------------------------------------------ Company

fn companies() -> impl IntoView {
    let c = ctx();
    let s = move || settings(c);
    let remove_now = move |name: String| {
        let active = c
            .info
            .with_untracked(|i| i.as_ref().and_then(|i| i.settings.active_company.clone()));
        spawn_local(async move {
            // Its package goes first: once the company is forgotten, nothing of it can be
            // saved.
            if active.as_deref() == Some(name.as_str()) {
                c.close_package().await;
            }
            match api::call::<Settings>("company_remove", json!({ "name": name })).await {
                Ok(s) => {
                    c.set_settings(s);
                    c.index.set(None);
                    c.selected.set(None);
                    c.load_index(false);
                }
                Err(e) => c.fail(e),
            }
        });
    };
    let remove = move |name: String, root: String| {
        let active = c.info.with_untracked(|i| {
            i.as_ref()
                .is_some_and(|i| i.settings.active_company.as_deref() == Some(name.as_str()))
        });
        let running = c
            .busy()
            .filter(|_| active)
            .map(|what| {
                format!(
                    "\n\n{what} is still running; its result is then only noted under Activity."
                )
            })
            .unwrap_or_default();
        c.confirm_final(
            format!("Remove {name}"),
            format!("adtwrap forgets the company. Its folder {root} and the packages in it are left as they are; Add company with the same folder brings it back.{running}"),
            "Remove",
            move || remove_now(name.clone()),
        );
    };
    let rows = move || {
        let s = s();
        let active = s.active_company.clone();
        s.companies.into_iter().map(|co| {
            let (n1, n2, root) = (co.name.clone(), co.name.clone(), co.root.clone());
            let is_active = active.as_deref() == Some(co.name.as_str());
            view! {
                <tr>
                    <td><b>{co.name.clone()}</b>{is_active.then(|| view! { " " <span class="badge ok">"active"</span> })}</td>
                    <td class="mono">{co.root.clone()}</td>
                    <td style="white-space:nowrap">
                        {(!is_active).then(|| view! {
                            <button class="btn small" type="button" title="Make it the active company; its settings are shown below"
                                on:click=move |_| c.use_company(n1.clone(), false)>"Use"</button>
                            " "
                        })}
                        <button class="btn small ghost" type="button" title="Forget the company; the folder is left alone"
                            on:click=move |_| remove(n2.clone(), root.clone())>"Remove"</button>
                    </td>
                </tr>
            }
        }).collect_view()
    };
    view! {
        <section class="group">
            <h3>"Companies"</h3>
            <div class="tablewrap"><table class="list">
                <thead><tr><th>"Name"</th><th>"Root folder"</th><th></th></tr></thead>
                <tbody>{rows}</tbody>
            </table></div>
            <div class="row-actions"><button class="btn" type="button" on:click=move |_| c.modal.set(Modal::AddCompany)>"+ Add company…"</button></div>
        </section>
    }
}

/// A text field of company.toml at `path`, saved when left.
fn company_text(
    co: Co,
    path: &'static str,
    label: &'static str,
    mono: bool,
    hint: &'static str,
) -> impl IntoView {
    view! {
        <div class="field"><label>{label}</label>
            <input type="text" class:mono=mono aria-label=label prop:value=move || co.text(path)
                on:change=move |ev| co.save(patch_at(path, text_or_null(&event_target_value(&ev)))) />
            {(!hint.is_empty()).then(|| view! { <span class="inherit">{hint}</span> })}
        </div>
    }
}

/// What the company tabs show without a company: why, or the error loading it.
fn no_company(co: Co) -> impl IntoView {
    view! {
        <section class="group">
            {move || match co.error.get() {
                Some(e) => view! { <p class="err-text">{e}</p> }.into_any(),
                None => view! { <p class="note">"Add a company first: its settings live in its folder."</p> }.into_any(),
            }}
        </section>
    }
}

fn company_tab(co: Co) -> impl IntoView {
    let saved_in = move || {
        co.view.with(|v| {
            v.as_ref()
                .map(|v| format!("{}\\.adtwrap\\company.toml", v.root))
        })
    };
    view! {
        {companies()}
        <Show when=move || co.loaded() fallback=move || no_company(co)>
            <p class="hint" style="margin:0 0 12px">"The active company's settings, saved in "<span class="mono">{saved_in}</span>
                " as each field is left. Passwords and tokens are never stored there. CompanyName, branding, the Active Setup prefix and what new packages start with are part of a template: see Templates."</p>
            {ignore_list(co)}
        </Show>
    }
}

/// `.adtwrap\footprint-ignore.txt` as a list: what no package's footprint counts.
fn ignore_list(co: Co) -> impl IntoView {
    let new = RwSignal::new(String::new());
    let add = move || {
        let p = new.get_untracked().trim().to_string();
        if p.is_empty() {
            return;
        }
        let mut list = co.ignore.get_untracked();
        list.push(p);
        co.save_ignore(list);
        new.set(String::new());
    };
    let row = move |pattern: String| {
        let p = pattern.clone();
        view! {
            <tr>
                <td class="mono">{pattern}</td>
                <td style="width:1%"><button class="x" type="button" aria-label="Remove"
                    on:click=move |_| {
                        let mut list = co.ignore.get_untracked();
                        list.retain(|x| *x != p);
                        co.save_ignore(list);
                    }>"✕"</button></td>
            </tr>
        }
    };
    view! {
        <section class="group"><h3>"Footprint ignore list"</h3>
            <p class="note" style="margin:0 0 8px">"Entries a test's footprint leaves out for every package of this company: what Windows changes on its own, shared runtimes. "
                <span class="mono">"file:"</span>", "<span class="mono">"registry:"</span>", "<span class="mono">"service:"</span>" and the like in front limit a pattern to one kind; "
                <span class="mono">"*"</span>" is any run of characters. Kept in "<span class="mono">".adtwrap\\footprint-ignore.txt"</span>"."</p>
            <div class="tablewrap"><table class="list">
                <tbody><For each=move || co.ignore.get() key=|p: &String| p.to_ascii_lowercase() children=row /></tbody>
            </table></div>
            <Show when=move || co.ignore.with(Vec::is_empty)>
                <p class="note">"Nothing yet. "<span class="mono">"Ignore for the company"</span>" on a test's footprint adds a line here."</p>
            </Show>
            <div class="row-actions">
                <input type="text" class="mono" style="flex:1;min-width:240px" aria-label="Pattern to ignore"
                    placeholder="registry:HKLM\\SOFTWARE\\Microsoft\\Windows Defender\\*"
                    prop:value=new on:input=move |ev| new.set(event_target_value(&ev))
                    on:keydown=move |ev| if ev.key() == "Enter" { add() } />
                <button class="btn small" type="button" on:click=move |_| add()>"+ Pattern"</button>
            </div>
        </section>
    }
}

// ------------------------------------------------------------------------------ Template fields

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    /// A select of (value, label); `true`/`false` are saved as switches.
    Choice(&'static [(&'static str, &'static str)]),
    /// Whole numbers, comma separated.
    Ints,
    /// Words, comma separated.
    Words,
    Number,
    Text,
}

/// A field of a template, with what applies when it is not set.
#[derive(Clone, Copy)]
pub(crate) struct Spec {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub built_in: &'static str,
}

pub(crate) const ON_OFF: &[(&str, &str)] = &[("true", "On"), ("false", "Off")];

/// A default as the field shows it.
pub(crate) fn shown(v: &Value, kind: Kind) -> String {
    match (v, kind) {
        (Value::Bool(b), Kind::Choice(_)) => b.to_string(),
        (Value::Array(a), _) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(", "),
        (Value::String(s), _) => s.clone(),
        (Value::Null, _) => String::new(),
        (other, _) => other.to_string(),
    }
}

/// The typed text as the value to save; `null` when empty, an error when it does not fit.
pub(crate) fn parsed(text: &str, kind: Kind) -> Result<Value, String> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(Value::Null);
    }
    let parts = || t.split(',').map(str::trim).filter(|p| !p.is_empty());
    match kind {
        Kind::Choice(_) => Ok(match t {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            other => other.into(),
        }),
        Kind::Ints => parts()
            .map(|p| {
                p.parse::<i64>()
                    .map_err(|_| format!("{p} is not a whole number"))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(|v| json!(v)),
        Kind::Words => Ok(json!(parts().collect::<Vec<_>>())),
        Kind::Number => t
            .parse::<u32>()
            .map(|n| json!(n))
            .map_err(|_| format!("{t} is not a whole number")),
        Kind::Text => Ok(t.into()),
    }
}

// ------------------------------------------------------------------------------ Test and sandbox

fn test_tab() -> impl IntoView {
    let c = ctx();
    let s = move || settings(c);
    let t = move || s().test;
    let choices = c.test_choices;
    let info = move |f: fn(&crate::dto::AppInfo) -> String| {
        c.info.with(|i| i.as_ref().map(f).unwrap_or_default())
    };
    // A default changes the Test step's choice as well, so the next run uses it.
    let set_text = move |key: &'static str, v: String| {
        match key {
            "place" => choices.place.set(v.clone()),
            "sequence" => choices.sequence.set(v.clone()),
            _ => choices.mode.set(v.clone()),
        }
        c.patch_settings(json!({ "test": { key: v } }));
    };
    let set_flag = move |key: &'static str, on: bool| {
        match key {
            "network" => choices.network.set(on),
            "footprint" => choices.footprint.set(on),
            _ => choices.keep_open.set(on),
        }
        c.patch_settings(json!({ "test": { key: on } }));
    };
    let flag = move |key: &'static str, label: &'static str, help: &'static str| {
        let on = move || {
            let t = t();
            match key {
                "network" => t.network,
                "footprint" => t.footprint,
                _ => t.keep_open,
            }
        };
        view! {
            <label class="toggle"><input type="checkbox" prop:checked=on
                on:change=move |ev| set_flag(key, event_target_checked(&ev)) />
                <span>{label}<small>{help}</small></span></label>
        }
    };
    let set_sandbox = move |v: String| {
        c.patch_settings(json!({ "paths": { "sandbox": text_or_null(&v) } }));
    };
    view! {
        <section class="group">
            <h3>"Test defaults"</h3>
            <p class="note" style="margin:0 0 10px">"What the Test step and Build and test start with. Each can still be changed there for the package open."</p>
            <div class="grid">
                <div class="field"><label>"Where"</label>
                    <select aria-label="Where" on:change=move |ev| set_text("place", event_target_value(&ev))>
                        <option value="sandbox" selected=move || t().place == "sandbox">"Windows Sandbox"</option>
                        <option value="local" selected=move || t().place == "local">"This machine"</option>
                    </select></div>
                <div class="field"><label>"Steps"</label>
                    <select aria-label="Steps" on:change=move |ev| set_text("sequence", event_target_value(&ev))>
                        {TEST_SEQUENCES.iter().map(|(v, l)| view! { <option value=*v selected=move || t().sequence == *v>{*l}</option> }).collect_view()}
                    </select></div>
                <div class="field"><label>"Deploy mode"</label>
                    <select aria-label="Deploy mode" on:change=move |ev| set_text("mode", event_target_value(&ev))>
                        {["Silent", "Interactive", "NonInteractive"].into_iter().map(|m| view! { <option value=m selected=move || t().mode == m>{m}</option> }).collect_view()}
                    </select></div>
            </div>
            <div class="toggles" style="margin-top:12px">
                {flag("footprint", "Check for leftovers", "Records what every step changes; an uninstall that leaves something behind fails.")}
                {flag("keep_open", "Keep the sandbox open", "Look around after the run.")}
            </div>
            <div class="field" style="margin-top:12px">
                <label>"Also check"</label>
                <div class="checks">{TEST_CHECKS.iter().map(|(v, l, help)| view! {
                    <label class="toggle"><input type="checkbox"
                        prop:checked=move || t().checks.iter().any(|x| x == v)
                        on:change=move |ev| {
                            let on = event_target_checked(&ev);
                            let mut list = t().checks;
                            list.retain(|x| x != v);
                            if on { list.push(v.to_string()); }
                            choices.checks.set(list.clone());
                            c.patch_settings(json!({ "test": { "checks": list } }));
                        } />
                        <span>{*l}<small>{*help}</small></span></label>
                }).collect_view()}</div>
            </div>
        </section>
        <section class="group">
            <h3>"Windows Sandbox"</h3>
            <div class="grid">
                <div class="field wide"><label>"Work folder"</label>
                    <div style="display:flex;gap:8px">
                        <input type="text" class="mono" aria-label="Windows Sandbox work folder" style="flex:1"
                            placeholder=move || info(|i| i.sandbox_default.clone())
                            prop:value=move || s().paths.sandbox.unwrap_or_default()
                            on:change=move |ev| set_sandbox(event_target_value(&ev)) />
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
                <div class="field"><label>"Memory (MB)"</label>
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
                    {flag("network", "Network access", "Off by default, so a test proves the package needs nothing from the network.")}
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
    }
}

// ------------------------------------------------------------------------------ Toolkit

fn toolkit_tab() -> impl IntoView {
    let c = ctx();
    let s = move || settings(c);
    let info = move |f: fn(&crate::dto::AppInfo) -> String| {
        c.info.with(|i| i.as_ref().map(f).unwrap_or_default())
    };
    let fetching = RwSignal::new(false);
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
    let source = move || s().psadt.source;
    view! {
        <section class="group">
            <h3>"PSAppDeployToolkit"</h3>
            <div class="grid">
                <div class="field" style="grid-column:span 2"><label>"Source"</label>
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
            <div class="row-actions">
                <button class="btn small" type="button" prop:disabled=fetching on:click=fetch>
                    {move || if fetching.get() { "Fetching…" } else { "Fetch the default version now" }}</button>
            </div>
        </section>
        <section class="group">
            <h3>"Cache"</h3>
            <div class="grid">
                <div class="field wide"><label>"PSADT cache"</label>
                    <input type="text" class="mono" aria-label="PSADT cache" placeholder=move || info(|i| i.cache_dir.clone())
                        prop:value=move || s().paths.psadt_cache.unwrap_or_default()
                        on:change=move |ev| c.patch_settings(json!({ "paths": { "psadt_cache": text_or_null(&event_target_value(&ev)) } })) />
                    <span class="inherit">{move || info(|i| format!("Verified toolkit versions are kept here. Empty means {}.", i.cache_dir))}</span>
                </div>
            </div>
        </section>
    }
}

// ------------------------------------------------------------------------------ Publishing

fn publishing_tab(co: Co) -> impl IntoView {
    let c = ctx();
    let s = move || settings(c);
    let feature = move |key: &'static str, label: &'static str, hint: &'static str| {
        let on = move || {
            let f = s().features;
            match key {
                "intune" => f.intune,
                "sccm" => f.sccm,
                _ => f.workspaceone,
            }
        };
        view! {
            <label class="toggle"><input type="checkbox" prop:checked=on
                on:change=move |ev| c.patch_settings(json!({ "features": { key: event_target_checked(&ev) } })) />
                <span>{label}<small>{hint}</small></span></label>
        }
    };
    let method = move || match co.text("signing.method") {
        m if m.is_empty() => "none".to_string(),
        m => m,
    };
    let dp = move || {
        co.value("sccm.dp_groups")
            .and_then(|v| v.as_array().cloned())
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    };
    let company_name = move || {
        co.view
            .with_untracked(|v| v.as_ref().map(|v| v.name.clone()))
            .unwrap_or_default()
    };
    view! {
        <section class="group">
            <h3>"Deployment tools"</h3>
            <div class="toggles">
                {feature("intune", "Microsoft Intune", "Off hides the .intunewin output, Company Portal fields, tenant settings and publishing.")}
                {feature("sccm", "Configuration Manager (SCCM)", "Off hides site settings, content share, DP groups and publishing.")}
                {feature("workspaceone", "Workspace ONE", "Off hides the zip and detection script for the UEM console.")}
            </div>
            <p class="hint" style="margin:10px 0 0">"The PSADT package and the detection script are built either way. Workspace ONE adds a zip and a detection script to upload in the UEM console; adtwrap does not connect to Workspace ONE. With all three off, the Publish step is hidden."</p>
        </section>
        <section class="group" data-feature="intune"><h3>"Intune"</h3><div class="grid">
            <div class="field"><label>"IntuneWinAppUtil.exe"</label>
                <input type="text" class="mono" aria-label="IntuneWinAppUtil.exe"
                    prop:value=move || s().paths.intune_win_app_util.unwrap_or_default()
                    on:change=move |ev| c.patch_settings(json!({ "paths": { "intune_win_app_util": text_or_null(&event_target_value(&ev)) } })) />
                <span class="inherit">"On this computer; kept in your settings."</span></div>
            <Show when=move || co.loaded()>
                {company_text(co, "intune.tenant_id", "Tenant ID", true, "The directory ID, or a domain of the tenant.")}
                {company_text(co, "intune.client_id", "App registration (client ID)", true, "For Publish to Intune: an app registration in Entra ID with the platform Mobile and desktop applications, redirect URI http://localhost, and the delegated Microsoft Graph permission DeviceManagementApps.ReadWrite.All with admin consent.")}
                <div class="field">
                    <label class="toggle"><input type="checkbox" aria-label="Remember the Intune sign-in"
                        prop:checked=move || co.value("intune.remember_sign_in").and_then(|v| v.as_bool()).unwrap_or(true)
                        on:change=move |ev| {
                            // On is the default and is not written; off is.
                            let on = event_target_checked(&ev);
                            co.save(patch_at("intune.remember_sign_in", if on { Value::Null } else { Value::Bool(false) }));
                        } />
                        <span>"Remember the Intune sign-in"<small>"Kept in Windows Credential Manager for each packager on this computer. Off keeps it in memory only: everyone signs in again each time adtwrap starts, and a sign-in remembered earlier is removed."</small></span></label>
                </div>
            </Show>
        </div></section>
        <Show when=move || co.loaded() fallback=move || no_company(co)>
            <section class="group" data-feature="sccm"><h3>"Configuration Manager"</h3><div class="grid">
                {company_text(co, "sccm.site_server", "Site server", true, "")}
                {company_text(co, "sccm.site_code", "Site code", true, "")}
                {company_text(co, "sccm.content_share", "Content source share", true, "")}
                <div class="field"><label>"DP groups"</label>
                    <input type="text" aria-label="DP groups" prop:value=dp
                        on:change=move |ev| {
                            let groups: Vec<String> = event_target_value(&ev)
                                .split(',')
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                            co.save(json!({ "sccm": { "dp_groups": groups } }));
                        } />
                    <span class="inherit">"Comma separated."</span></div>
            </div></section>
            <section class="group"><h3>"Code signing"</h3><div class="grid">
                <div class="field"><label>"Method"</label>
                    <select aria-label="Method" on:change=move |ev| co.save(json!({ "signing": { "method": event_target_value(&ev) } }))>
                        {[("none", "Not signed"), ("thumbprint", "Certificate thumbprint"), ("pfx", "PFX file"), ("trusted-signing", "Azure Trusted Signing (not yet)")]
                            .into_iter().map(|(v, l)| view! { <option value=v selected=move || method() == v>{l}</option> }).collect_view()}
                    </select></div>
                {company_text(co, "signing.thumbprint", "Thumbprint", true, "")}
                {company_text(co, "signing.pfx_path", "PFX file", true, "")}
                {company_text(co, "signing.timestamp_server", "Timestamp server", true, "")}
                {company_text(co, "signing.trusted_signing_account", "Trusted Signing account", true, "")}
            </div></section>
            <Show when=move || method() == "pfx">
                {move || pfx_password(company_name(), co)}
            </Show>
            <p class="hint">"Publishing and signing settings belong to the company and are saved in its company.toml."</p>
        </Show>
    }
}

/// The PFX password goes straight to Windows Credential Manager; it is never shown again.
fn pfx_password(company: String, co: Co) -> impl IntoView {
    let c = co.c;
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
                    co.view.update(|l| {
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
    let set = move || {
        co.view
            .with(|l| l.as_ref().is_some_and(|l| l.pfx_password_set))
    };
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
