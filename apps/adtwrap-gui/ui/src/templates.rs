//! Company templates: the Templates tab in Settings, where they are made, and the
//! Template box in General, where a package takes one.
//!
//! A template's settings are copied into a package when it is chosen, so the package
//! stands on its own; the branding and the files in the template folder are read at
//! build from the template the package names.

use adtwrap_types::{Action, DeploymentKind, Phase, Project, TemplateSettings};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};

use crate::api;
use crate::config_table::{config_table, with_key};
use crate::dto::{CompanyView, ScriptSaved, Snippets, TemplateScript, TemplateView};
use crate::editor::CodeEditor;
use crate::settings::{Kind, ON_OFF, Spec, parsed, shown};
use crate::state::{Ctx, View, ctx};

/// What a package without a template of its own gets: nothing beyond the toolkit.
const BUILTIN: &str = "builtin";

// ------------------------------------------------------------------------------ fields

const GENERAL: &[Spec] = &[
    Spec {
        key: "app.author",
        label: "Author",
        kind: Kind::Text,
        built_in: "the packager",
    },
    Spec {
        key: "app.lang",
        label: "Language",
        kind: Kind::Text,
        built_in: "EN",
    },
    Spec {
        key: "app.script_version",
        label: "Script version",
        kind: Kind::Text,
        built_in: "1.0.0",
    },
    Spec {
        key: "active_setup_prefix",
        label: "Active Setup key prefix",
        kind: Kind::Text,
        built_in: "none",
    },
];

const DEPLOYMENT: &[Spec] = &[
    Spec {
        key: "deployment.deploy_mode",
        label: "Deploy mode",
        kind: Kind::Choice(&[
            ("auto", "Auto"),
            ("interactive", "Interactive"),
            ("noninteractive", "NonInteractive"),
            ("silent", "Silent"),
        ]),
        built_in: "Auto",
    },
    Spec {
        key: "deployment.install_as",
        label: "Install for (new packages)",
        kind: Kind::Choice(&[
            ("system", "The computer (SYSTEM)"),
            ("user", "The signed-in user"),
        ]),
        built_in: "the computer",
    },
    Spec {
        key: "deployment.require_admin",
        label: "Require administrator",
        kind: Kind::Choice(ON_OFF),
        built_in: "on",
    },
    Spec {
        key: "deployment.suppress_reboot_exit_code",
        label: "Report 3010 as success",
        kind: Kind::Choice(ON_OFF),
        built_in: "off",
    },
    Spec {
        key: "deployment.success_exit_codes",
        label: "Success exit codes",
        kind: Kind::Ints,
        built_in: "0",
    },
    Spec {
        key: "deployment.reboot_exit_codes",
        label: "Restart exit codes",
        kind: Kind::Ints,
        built_in: "1641, 3010",
    },
    Spec {
        key: "deployment.oobe_detection",
        label: "OOBE detection",
        kind: Kind::Choice(ON_OFF),
        built_in: "on",
    },
    Spec {
        key: "deployment.session_detection",
        label: "Session detection",
        kind: Kind::Choice(ON_OFF),
        built_in: "on",
    },
    Spec {
        key: "deployment.terminal_server_mode",
        label: "Terminal Server mode",
        kind: Kind::Choice(ON_OFF),
        built_in: "off",
    },
    Spec {
        key: "deployment.mount_wim",
        label: "Mount WIM",
        kind: Kind::Choice(ON_OFF),
        built_in: "off",
    },
];

const BEHAVIOUR: &[Spec] = &[
    Spec {
        key: "behaviour.show_welcome",
        label: "Show the welcome dialog",
        kind: Kind::Choice(ON_OFF),
        built_in: "on",
    },
    Spec {
        key: "behaviour.allow_defer",
        label: "Allow deferral",
        kind: Kind::Choice(ON_OFF),
        built_in: "on",
    },
    Spec {
        key: "behaviour.defer_times",
        label: "Deferrals allowed",
        kind: Kind::Number,
        built_in: "3",
    },
    Spec {
        key: "behaviour.defer_days",
        label: "Defer for at most (days)",
        kind: Kind::Number,
        built_in: "no limit",
    },
    Spec {
        key: "behaviour.close_countdown",
        label: "Close-apps countdown (s)",
        kind: Kind::Number,
        built_in: "60",
    },
    Spec {
        key: "behaviour.persist_prompt",
        label: "Keep the prompt on top",
        kind: Kind::Choice(ON_OFF),
        built_in: "on",
    },
    Spec {
        key: "behaviour.check_disk_space",
        label: "Check disk space",
        kind: Kind::Choice(ON_OFF),
        built_in: "on",
    },
    Spec {
        key: "behaviour.minimize_windows",
        label: "Minimise windows",
        kind: Kind::Choice(ON_OFF),
        built_in: "off",
    },
    Spec {
        key: "behaviour.block_execution",
        label: "Block the apps while installing",
        kind: Kind::Choice(ON_OFF),
        built_in: "off",
    },
    Spec {
        key: "behaviour.custom_message",
        label: "Close-apps message",
        kind: Kind::Text,
        built_in: "none",
    },
    Spec {
        key: "behaviour.show_progress",
        label: "Show progress",
        kind: Kind::Choice(ON_OFF),
        built_in: "on",
    },
    Spec {
        key: "behaviour.show_completion",
        label: "Show completion",
        kind: Kind::Choice(ON_OFF),
        built_in: "off",
    },
    Spec {
        key: "behaviour.completion_message",
        label: "Completion message",
        kind: Kind::Text,
        built_in: "the toolkit's",
    },
    Spec {
        key: "behaviour.restart_prompt",
        label: "Restart prompt",
        kind: Kind::Choice(ON_OFF),
        built_in: "off",
    },
    Spec {
        key: "behaviour.restart_countdown",
        label: "Restart countdown (s)",
        kind: Kind::Number,
        built_in: "none",
    },
];

const PORTAL: &[Spec] = &[
    Spec {
        key: "portal.information_url",
        label: "Information URL",
        kind: Kind::Text,
        built_in: "none",
    },
    Spec {
        key: "portal.categories",
        label: "Categories",
        kind: Kind::Words,
        built_in: "none",
    },
];

const BRANDING: &[Spec] = &[Spec {
    key: "branding.company_name",
    label: "CompanyName in dialogs",
    kind: Kind::Text,
    built_in: "PSAppDeployToolkit",
}];

fn at<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(v, |v, k| v.get(k))
}

/// `settings` with `path` set to `value` (`null` unsets it).
fn with_value(
    settings: &TemplateSettings,
    path: &str,
    value: Value,
) -> Result<TemplateSettings, String> {
    let mut v = serde_json::to_value(settings).map_err(|e| e.to_string())?;
    let parts: Vec<&str> = path.split('.').collect();
    let mut cur = &mut v;
    for k in &parts[..parts.len() - 1] {
        if !cur.get(*k).is_some_and(Value::is_object) {
            cur[*k] = json!({});
        }
        cur = &mut cur[*k];
    }
    let last = parts[parts.len() - 1];
    if value.is_null() {
        if let Some(o) = cur.as_object_mut() {
            o.remove(last);
        }
    } else {
        cur[last] = value;
    }
    serde_json::from_value(v).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------------------ Templates tab

/// The tab's state. Async code reaches the window through `c`.
#[derive(Clone, Copy)]
struct Tp {
    c: Ctx,
    company: RwSignal<Option<CompanyView>>,
    /// The template being edited.
    open: RwSignal<Option<TemplateView>>,
    /// A save of the open template was refused: someone else saved it since it was read
    /// here. Nothing more is saved until it is read again.
    conflict: RwSignal<bool>,
}

/// What a save refused for a colleague's save since says (the backend's words).
fn changed_elsewhere(e: &str) -> bool {
    e.contains("was changed by someone else")
}

/// The line in an editor whose save was refused, with Reload.
fn conflict_line(reload: impl Fn() + 'static) -> impl IntoView {
    view! {
        <p class="err-text conflict-line" role="alert">
            <span>"Changed by someone else. Reload to see their version; your unsaved change here is not saved."</span>
            <button class="btn small" type="button" on:click=move |_| reload()>"Reload"</button>
        </p>
    }
}

impl Tp {
    fn company_name(&self) -> Option<String> {
        self.company
            .with_untracked(|v| v.as_ref().map(|v| v.name.clone()))
    }

    fn load(self, name: String) {
        let Some(company) = self.company_name() else {
            return;
        };
        spawn_local(async move {
            match api::call::<TemplateView>(
                "template_get",
                json!({ "company": company, "name": name }),
            )
            .await
            {
                Ok(t) => {
                    self.conflict.set(false);
                    self.open.set(Some(t));
                }
                Err(e) => self.c.say(e),
            }
        });
    }

    /// Saves the open template with `f` applied. The save names the version it was read as;
    /// when someone else saved the template since, it is refused and no more is saved
    /// until the template is read again (Reload).
    fn change(self, f: impl FnOnce(&mut TemplateSettings) -> Result<(), String>) {
        let Some(company) = self.company_name() else {
            return;
        };
        let Some(open) = self.open.get_untracked() else {
            return;
        };
        let mut settings = open.settings.clone();
        if let Err(e) = f(&mut settings) {
            self.c.say(e);
            return;
        }
        if settings == open.settings || self.conflict.get_untracked() {
            return;
        }
        spawn_local(async move {
            match api::call::<TemplateView>(
                "template_save",
                json!({ "company": company, "name": open.name, "settings": settings, "read_as": open.version }),
            )
            .await
            {
                Ok(t) => {
                    self.open.set(Some(t));
                    self.refresh_list();
                }
                Err(e) if changed_elsewhere(&e) => {
                    self.conflict.set(true);
                }
                Err(e) => self.c.say(e),
            }
        });
    }

    fn refresh_list(self) {
        let Some(company) = self.company_name() else {
            return;
        };
        spawn_local(async move {
            if let Ok(v) = api::call::<CompanyView>("company_get", json!({ "name": company })).await
            {
                self.company.set(Some(v));
            }
        });
    }

    /// Runs a command that returns the company, then opens `then`.
    fn company_call(self, cmd: &'static str, mut args: Value, then: Option<String>) {
        let Some(company) = self.company_name() else {
            return;
        };
        args["company"] = company.into();
        spawn_local(async move {
            match api::call::<CompanyView>(cmd, args).await {
                Ok(v) => {
                    self.company.set(Some(v));
                    match then {
                        Some(n) => self.load(n),
                        None => self.open.set(None),
                    }
                }
                Err(e) => self.c.say(e),
            }
        });
    }
}

pub fn tab(
    company: RwSignal<Option<CompanyView>>,
    error: RwSignal<Option<String>>,
) -> impl IntoView {
    let c = ctx();
    let tp = Tp {
        c,
        company,
        open: RwSignal::new(None),
        conflict: RwSignal::new(false),
    };
    // The default template first, else the first one.
    Effect::new(move |_| {
        let first = company.with(|v| {
            v.as_ref().and_then(|v| {
                v.template_info
                    .iter()
                    .find(|t| t.is_default)
                    .or_else(|| v.template_info.first())
                    .map(|t| t.name.clone())
            })
        });
        if tp.open.with_untracked(Option::is_none)
            && let Some(name) = first
        {
            tp.load(name);
        }
    });
    // The editor is rebuilt only when another template is opened, not on each save.
    let open_name = Memo::new(move |_| tp.open.with(|o| o.as_ref().map(|o| o.name.clone())));
    let new_name = RwSignal::new(String::new());
    let create = move |from: Option<String>, settings: Option<TemplateSettings>| {
        let name = new_name.get_untracked().trim().to_string();
        if name.is_empty() {
            c.say("Give the template a name first");
            return;
        }
        new_name.set(String::new());
        tp.company_call(
            "template_create",
            json!({ "name": name, "from": from, "settings": settings }),
            Some(name.clone()),
        );
    };
    let from_package = move |_| {
        let Some(p) = c.project.get_untracked() else {
            c.say("Open a package first");
            return;
        };
        create(None, Some(TemplateSettings::capture(&p)));
    };
    let list = move || {
        company.with(|v| {
            v.as_ref()
                .map(|v| v.template_info.clone())
                .unwrap_or_default()
        })
    };
    let row = move |t: crate::dto::TemplateEntry| {
        let name = t.name.clone();
        let n2 = name.clone();
        let selected = move || tp.open.with(|o| o.as_ref().is_some_and(|o| o.name == n2));
        view! {
            <li><button type="button" class="tpl-item" aria-pressed=move || selected().to_string()
                on:click=move |_| tp.load(name.clone())>
                <b>{t.name.clone()}</b>
                {t.is_default.then(|| view! { " " <span class="badge ok">"default"</span> })}
                {t.description.clone().map(|d| view! { <small>{d}</small> })}
            </button></li>
        }
    };
    let legacy = move || company.with(|v| v.as_ref().is_some_and(|v| v.legacy_defaults));
    // The folder's permissions decide whether templates can be changed here.
    let writable = move || company.with(|v| v.as_ref().is_none_or(|v| v.writable));
    let problem = move || company.with(|v| v.as_ref().and_then(|v| v.templates_problem.clone()));
    let move_defaults = move |_| {
        c.confirm_final(
            "Move the company's defaults into a template",
            "The package defaults, config.psd1 defaults, CompanyName, branding and Active Setup prefix in company.toml move into the company's default template (or a new template named standard, which becomes the default). Values the template already sets stay. Existing packages are not changed; they pick up the branding from the template when they name it.",
            "Move them",
            move || tp.company_call("template_move_defaults", json!({}), None),
        );
    };

    view! {
        <Show when=move || company.with(Option::is_some) fallback=move || view! {
            <section class="group">{move || match error.get() {
                Some(e) => view! { <p class="err-text">{e}</p> }.into_any(),
                None => view! { <p class="note">"Add a company first: its templates live in its folder."</p> }.into_any(),
            }}</section>
        }>
            {crate::settings::read_only_note(company)}
            <p class="hint gap-below-12">"A template is a company standard for packages: PSADT settings, config.psd1 values, standard steps and branding. A package takes its settings when the template is chosen in General, and keeps them; changing a template later leaves existing packages alone. Templates live in "<span class="mono">".adtwrap\\templates"</span>", one folder each. Testing is not part of a template."</p>
            <Show when=move || legacy() && writable()>
                <section class="group callout">
                    <p class="gap-below">"company.toml still has package defaults, config.psd1 defaults or branding from before templates. They keep working until they are moved."</p>
                    <button class="btn" type="button" on:click=move_defaults>"Move them into a template…"</button>
                </section>
            </Show>
            <div class="tpl-layout">
                <aside class="tpl-list">
                    <ul><For each=list key=|t| (t.name.clone(), t.is_default, t.description.clone()) children=row /></ul>
                    {move || match problem() {
                        Some(p) => view! { <p class="err-text" role="alert">{format!("The templates cannot be read: {p}")}</p> }.into_any(),
                        None => list().is_empty().then(|| view! { <p class="note">"No templates yet."</p> }).into_any(),
                    }}
                    <fieldset class="lock" prop:disabled=move || !writable()>
                    <div class="tpl-new">
                        <input type="text" placeholder="New template name" aria-label="New template name"
                            prop:value=new_name on:input=move |ev| new_name.set(event_target_value(&ev))
                            on:keydown=move |ev| if ev.key() == "Enter" { create(None, None) } />
                        <div class="row-actions" style="margin-top:6px">
                            <button class="btn small" type="button" on:click=move |_| create(None, None)>"+ Empty"</button>
                            <button class="btn small" type="button" title="A copy of the template shown, files and all"
                                prop:disabled=move || tp.open.with(Option::is_none)
                                on:click=move |_| create(tp.open.with_untracked(|o| o.as_ref().map(|o| o.name.clone())), None)>"+ Copy"</button>
                            <button class="btn small" type="button" title="The settings, config.psd1 values and Pre and Post steps of the package that is open"
                                prop:disabled=move || c.project.with(Option::is_none)
                                on:click=from_package>"+ From the open package"</button>
                        </div>
                    </div>
                    </fieldset>
                </aside>
                // Another template can still be looked at; nothing in it can be changed.
                <div class="tpl-edit">
                {move || tp.conflict.get().then(|| conflict_line(move || {
                    if let Some(n) = open_name.get_untracked() {
                        tp.load(n);
                    }
                }))}
                <fieldset class="lock" prop:disabled=move || !writable()>
                    {move || open_name.get().map(|n| editor(tp, n))}
                </fieldset></div>
            </div>
        </Show>
    }
}

/// The editor for the open template; rebuilt only when another template is opened.
fn editor(tp: Tp, name: String) -> impl IntoView {
    let c = tp.c;
    let value = move |path: &str| {
        tp.open.with(|o| {
            o.as_ref()
                .and_then(|o| serde_json::to_value(&o.settings).ok())
                .and_then(|v| at(&v, path).cloned())
                .unwrap_or(Value::Null)
        })
    };
    let field = move |spec: Spec| {
        let Spec {
            key,
            label,
            kind,
            built_in,
        } = spec;
        let current = move || shown(&value(key), kind);
        let save = move |text: String| match parsed(&text, kind) {
            Ok(v) => tp.change(move |s| {
                *s = with_value(s, key, v)?;
                Ok(())
            }),
            Err(e) => c.say(e),
        };
        let not_set = format!("Not set (new: {built_in})");
        let control = match kind {
            Kind::Choice(options) => view! {
                <select aria-label=label on:change=move |ev| save(event_target_value(&ev))>
                    <option value="" selected=move || current().is_empty()>{not_set}</option>
                    {options.iter().map(|(v, l)| view! { <option value=*v selected=move || current() == *v>{*l}</option> }).collect_view()}
                </select>
            }
            .into_any(),
            _ => view! {
                <input type="text" aria-label=label placeholder=not_set
                    prop:value=current on:change=move |ev| save(event_target_value(&ev)) />
            }
            .into_any(),
        };
        view! {
            <div class="field" data-key=key><label>{label}</label>{control}</div>
        }
    };
    let fields = move |specs: &'static [Spec]| specs.iter().map(|s| field(*s)).collect_view();
    let is_default = move || {
        tp.company.with(|v| {
            v.as_ref().is_some_and(|v| {
                v.config.get("default_template").and_then(Value::as_str)
                    == Some(name_of(tp).as_str())
            })
        })
    };
    let set_default = move |on: bool| {
        let Some(company) = tp.company_name() else {
            return;
        };
        let patch =
            json!({ "default_template": if on { Value::from(name_of(tp)) } else { Value::Null } });
        spawn_local(async move {
            match api::call::<CompanyView>(
                "company_save",
                json!({ "name": company, "patch": patch }),
            )
            .await
            {
                Ok(v) => tp.company.set(Some(v)),
                Err(e) => c.say(e),
            }
        });
    };
    let rename_to = RwSignal::new(String::new());
    let rename = move |_| {
        let to = rename_to.get_untracked().trim().to_string();
        if to.is_empty() || to == name_of(tp) {
            return;
        }
        rename_to.set(String::new());
        tp.company_call(
            "template_rename",
            json!({ "from": name_of(tp), "to": to }),
            Some(to.clone()),
        );
    };
    let delete = move |_| {
        let n = name_of(tp);
        c.confirm_final(
            format!("Delete template {n}"),
            format!("The folder .adtwrap\\templates\\{n} is deleted with everything in it: its settings, branding images and files. Packages that took its settings keep them, but a build of a package that names it stops until another template is chosen."),
            "Delete",
            move || tp.company_call("template_delete", json!({ "name": n.clone() }), None),
        );
    };
    let show_folder = move |_| {
        let Some(dir) = tp
            .open
            .with_untracked(|o| o.as_ref().map(|o| o.dir.clone()))
        else {
            return;
        };
        spawn_local(async move {
            if let Err(e) = api::run("show_in_explorer", json!({ "path": dir })).await {
                c.say(e)
            }
        });
    };
    let problems = move || {
        tp.open
            .with(|o| o.as_ref().map(|o| o.problems.clone()).unwrap_or_default())
    };
    let config = Signal::derive(move || {
        tp.open.with(|o| {
            o.as_ref()
                .map(|o| o.settings.config.clone())
                .unwrap_or_default()
        })
    });
    let set_config = move |s: String, k: String, v| {
        tp.change(move |t| {
            with_key(&mut t.config, s, k, v);
            Ok(())
        })
    };
    let files = move || {
        tp.open
            .with(|o| o.as_ref().map(|o| o.files.clone()).unwrap_or_default())
    };

    view! {
        <section class="group">
            <h3>{name.clone()}</h3>
            <div class="grid">
                <div class="field wide"><label>"Description"</label>
                    <input type="text" aria-label="Description" placeholder="What the template is for, shown when it is chosen"
                        prop:value=move || value("description").as_str().unwrap_or_default().to_string()
                        on:change=move |ev| {
                            let v = event_target_value(&ev);
                            tp.change(move |s| { s.description = crate::widgets::opt(v); Ok(()) })
                        } /></div>
            </div>
            <label class="toggle mt-10"><input type="checkbox" prop:checked=is_default
                on:change=move |ev| set_default(event_target_checked(&ev)) />
                <span>"Default for new packages"<small>"A new package takes this template unless another is chosen."</small></span></label>
            <div class="row-actions mt-10">
                <input type="text" placeholder="New name" aria-label="New name" prop:value=rename_to
                    on:input=move |ev| rename_to.set(event_target_value(&ev)) />
                <button class="btn small" type="button" on:click=rename>"Rename"</button>
                <button class="btn small" type="button" on:click=show_folder>"Show folder"</button>
                <button class="btn small ghost" type="button" on:click=delete>"Delete…"</button>
            </div>
            {move || {
                let list = problems();
                (!list.is_empty()).then(|| view! {
                    <ul class="diag-list mt-10">
                        {list.into_iter().map(|(k, m)| view! {
                            <li><span class="badge warn">"warning"</span>" "<span>{m}</span>" "<span class="loc">{k}</span></li>
                        }).collect_view()}
                    </ul>
                })
            }}
        </section>
        <section class="group"><h3>"General"</h3><div class="grid">{fields(GENERAL)}</div>
            <p class="note">"The Active Setup prefix goes before Vendor_Name in the key of a new package; existing packages keep theirs."</p></section>
        <section class="group"><h3>"Deployment"</h3><div class="grid">{fields(DEPLOYMENT)}</div>
            <p class="note">"Install for is only set on a new package whose installer does not say; on an existing package, General's Install for changes it."</p></section>
        <section class="group"><h3>"Behaviour"</h3><div class="grid">{fields(BEHAVIOUR)}</div>
            {processes(tp)}</section>
        <section class="group" data-feature="intune"><h3>"Company Portal"</h3><div class="grid">{fields(PORTAL)}</div>
            <p class="note">"Categories are comma separated."</p></section>
        <section class="group"><h3>"Toolkit config (config.psd1)"</h3>
            <p class="note gap-below">"Copied into the package's config.psd1 overrides when the template is chosen."</p>
            {config_table(config, set_config, Signal::stored(false), None, "No values: packages keep the toolkit's own.")}
        </section>
        {steps(tp)}
        {branding(tp, fields(BRANDING))}
        <section class="group"><h3>"Files"</h3>
            <p class="note gap-below">"Everything else in the template folder is laid over Release\\PSADT at build: Strings, Assets, extensions. The toolkit's own module is never replaced."</p>
            <ul class="mono files-list">{move || files().into_iter().map(|f| view! { <li>{f}</li> }).collect_view()}</ul>
            <Show when=move || files().is_empty()><p class="note">"No files: the toolkit's own are used."</p></Show>
            {script(tp)}
        </section>
    }
}

fn name_of(tp: Tp) -> String {
    tp.open
        .with_untracked(|o| o.as_ref().map(|o| o.name.clone()))
        .unwrap_or_default()
}

/// The processes to close, as names; set or not.
fn processes(tp: Tp) -> impl IntoView {
    let current = move || {
        tp.open.with(|o| {
            o.as_ref()
                .and_then(|o| o.settings.behaviour.processes_to_close.clone())
                .map(|v| {
                    v.iter()
                        .map(|p| p.name().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default()
        })
    };
    view! {
        <div class="grid mt-12">
            <div class="field wide" data-key="behaviour.processes_to_close"><label>"Processes to close"</label>
                <input type="text" class="mono" aria-label="Processes to close" placeholder="Not set (the package's own)"
                    prop:value=current
                    on:change=move |ev| {
                        let t = event_target_value(&ev);
                        tp.change(move |s| {
                            let names: Vec<adtwrap_types::ProcessToClose> = t.split(',')
                                .map(str::trim).filter(|n| !n.is_empty())
                                .map(|n| adtwrap_types::ProcessToClose::Name(n.into())).collect();
                            s.behaviour.processes_to_close = (!names.is_empty()).then_some(names);
                            Ok(())
                        })
                    } />
                <span class="inherit">"Names without .exe, comma separated. Usually the application's own; set here only for processes every package closes."</span>
            </div>
        </div>
    }
}

/// A change to one deployment type's list of template steps.
type StepsEdit = Box<dyn FnOnce(&mut Vec<Action>) + Send>;

/// The template's Pre and Post steps, by deployment type.
fn steps(tp: Tp) -> impl IntoView {
    let c = tp.c;
    let kind = RwSignal::new(DeploymentKind::Install);
    let phase = RwSignal::new(Phase::Pre);
    let snippets = RwSignal::new(Vec::<crate::dto::Snippet>::new());
    spawn_local(async move {
        if let Ok(s) = api::call::<Snippets>("snippets", api::None {}).await {
            snippets.try_set(s.snippets);
        }
    });
    let list = move || {
        tp.open.with(|o| {
            o.as_ref()
                .map(|o| o.settings.actions(kind.get()).to_vec())
                .unwrap_or_default()
        })
    };
    let edit = move |f: StepsEdit| {
        let k = kind.get_untracked();
        tp.change(move |s| {
            f(s.actions_mut(k));
            Ok(())
        });
    };
    let add = move |mut a: Action| {
        a.phase = phase.get_untracked();
        edit(Box::new(move |l| {
            // After the last step of its phase: Pre steps before Post ones.
            let at = match a.phase {
                Phase::Pre => l
                    .iter()
                    .position(|x| x.phase != Phase::Pre)
                    .unwrap_or(l.len()),
                _ => l.len(),
            };
            l.insert(at, a);
        }));
    };
    let pick_snippet = move |ev: leptos::ev::Event| {
        let v = event_target_value(&ev);
        if let Ok(i) = v.parse::<usize>()
            && let Some(s) = snippets.with_untracked(|l| l.get(i).cloned())
        {
            add(s.action);
        }
    };
    let script_text = RwSignal::new(String::new());
    let add_script = move |_| {
        let t = script_text.get_untracked();
        if t.trim().is_empty() {
            return;
        }
        script_text.set(String::new());
        add(Action {
            script: Some(t),
            ..Default::default()
        });
    };
    let from_package = move |_| {
        let Some(p) = c.project.get_untracked() else {
            c.say("Open a package first");
            return;
        };
        let k = kind.get_untracked();
        let taken: Vec<Action> = p
            .actions(k)
            .iter()
            .filter(|a| a.phase != Phase::Main)
            .cloned()
            .collect();
        if taken.is_empty() {
            c.say(format!(
                "The open package has no Pre or Post {} steps",
                k.key()
            ));
            return;
        }
        edit(Box::new(move |l| {
            for a in taken {
                if !l.contains(&a) {
                    l.push(a);
                }
            }
            l.sort_by_key(|a| a.phase != Phase::Pre);
        }));
    };
    let row = move |(i, a): (usize, Action)| {
        let what = a
            .description
            .clone()
            .or_else(|| a.command.clone())
            .unwrap_or_else(|| {
                a.script
                    .as_deref()
                    .and_then(|s| s.lines().next())
                    .unwrap_or("PowerShell")
                    .to_string()
            });
        let phase_word = match a.phase {
            Phase::Pre => "Pre",
            Phase::Main => "Main",
            Phase::Post => "Post",
        };
        let enabled = a.enabled;
        view! {
            <tr class:off=!enabled>
                <td><span class="badge">{phase_word}</span></td>
                <td>{what}</td>
                <td style="white-space:nowrap">
                    <label class="toggle inline"><input type="checkbox" prop:checked=enabled
                        on:change=move |ev| { let on = event_target_checked(&ev); edit(Box::new(move |l| if let Some(a) = l.get_mut(i) { a.enabled = on })) } /><span>"On"</span></label>
                    <button class="btn small ghost" type="button" title="Earlier" on:click=move |_| edit(Box::new(move |l| if i > 0 && l[i - 1].phase == l[i].phase { l.swap(i - 1, i) }))>"↑"</button>
                    <button class="btn small ghost" type="button" title="Later" on:click=move |_| edit(Box::new(move |l| if i + 1 < l.len() && l[i + 1].phase == l[i].phase { l.swap(i, i + 1) }))>"↓"</button>
                    <button class="x" type="button" aria-label="Remove" on:click=move |_| edit(Box::new(move |l| { if i < l.len() { l.remove(i); } }))>"✕"</button>
                </td>
            </tr>
        }
    };
    let groups = move || {
        snippets.with(|list| {
            let mut names: Vec<String> = Vec::new();
            for s in list {
                if !names.contains(&s.group) {
                    names.push(s.group.clone());
                }
            }
            names
                .into_iter()
                .map(|g| {
                    let items: Vec<(usize, String)> = list
                        .iter()
                        .enumerate()
                        .filter(|(_, s)| s.group == g)
                        .map(|(i, s)| (i, s.title.clone()))
                        .collect();
                    view! { <optgroup label=g>{items.into_iter().map(|(i, t)| view! { <option value=i.to_string()>{t}</option> }).collect_view()}</optgroup> }
                })
                .collect_view()
        })
    };
    let tabs = [
        (DeploymentKind::Install, "Install"),
        (DeploymentKind::Uninstall, "Uninstall"),
        (DeploymentKind::Repair, "Repair"),
    ];
    view! {
        <section class="group"><h3>"Standard steps"</h3>
            <p class="note gap-below">"Pre steps go before the package's own steps and Post steps after them. Choosing another template takes these out again, unless the package changed them. Edit a step's parameters in a package, then take it here."</p>
            <div class="seg" role="group" aria-label="Deployment type" style="margin-bottom:10px">
                {tabs.into_iter().map(|(k, l)| view! {
                    <button type="button" aria-pressed=move || (kind.get() == k).to_string() on:click=move |_| kind.set(k)>{l}</button>
                }).collect_view()}
            </div>
            <div class="tablewrap"><table class="list">
                <tbody>{move || list().into_iter().enumerate().map(row).collect_view()}</tbody>
            </table></div>
            <Show when=move || list().is_empty()><p class="note">"No standard steps."</p></Show>
            <div class="row-actions">
                <select aria-label="Phase" on:change=move |ev| phase.set(if event_target_value(&ev) == "post" { Phase::Post } else { Phase::Pre })>
                    <option value="pre" selected=move || phase.get() == Phase::Pre>"Add as Pre"</option>
                    <option value="post" selected=move || phase.get() == Phase::Post>"Add as Post"</option>
                </select>
                <select aria-label="Insert snippet" prop:value="" on:change=pick_snippet>
                    <option value="" selected>"Insert snippet…"</option>
                    {groups}
                </select>
                <button class="btn small" type="button" prop:disabled=move || c.project.with(Option::is_none)
                    title="The open package's Pre and Post steps of this type" on:click=from_package>"Take from the open package"</button>
            </div>
            <div class="row-actions">
                <textarea class="mono" rows="2" style="flex:1;min-width:260px" aria-label="PowerShell" placeholder="Or a line of PowerShell, e.g. Write-ADTLogEntry -Message 'Contoso standard'"
                    prop:value=script_text on:input=move |ev| script_text.set(event_target_value(&ev))></textarea>
                <button class="btn small" type="button" on:click=add_script>"+ PowerShell step"</button>
            </div>
        </section>
    }
}

/// CompanyName, the accent colour and the logos, read at build.
fn branding(tp: Tp, company_name: impl IntoView) -> impl IntoView {
    let c = tp.c;
    let accent = move || {
        tp.open.with(|o| {
            o.as_ref()
                .and_then(|o| o.settings.branding.accent_color.clone())
                .unwrap_or_default()
        })
    };
    let set_accent = move |v: String| {
        tp.change(move |s| {
            s.branding.accent_color = crate::widgets::opt(v);
            Ok(())
        })
    };
    let image = move |field: &'static str, label: &'static str, hint: &'static str| {
        let path = move || {
            tp.open.with(|o| {
                o.as_ref().and_then(|o| {
                    let b = &o.settings.branding;
                    match field {
                        "icon" => b.icon.clone(),
                        "icon_dark" => b.icon_dark.clone(),
                        _ => b.banner.clone(),
                    }
                })
            })
        };
        let url = move || {
            tp.open
                .with(|o| o.as_ref().and_then(|o| o.images.get(field).cloned()))
        };
        let set = move |v: Option<String>| {
            tp.change(move |s| {
                let b = &mut s.branding;
                match field {
                    "icon" => b.icon = v,
                    "icon_dark" => b.icon_dark = v,
                    _ => b.banner = v,
                }
                Ok(())
            })
        };
        let pick = move |_| {
            let (Some(company), name) = (tp.company_name(), name_of(tp)) else {
                return;
            };
            spawn_local(async move {
                match api::call::<Option<String>>(
                    "template_pick_image",
                    json!({ "company": company, "name": name }),
                )
                .await
                {
                    Ok(Some(rel)) => set(Some(rel)),
                    Ok(None) => {}
                    Err(e) => c.say(e),
                }
            });
        };
        view! {
            <div class="field" data-key=format!("branding.{field}")><label>{label}</label>
                <div class="img-pick">
                    {move || match url() {
                        Some(u) => view! { <img src=u alt=label class=if field == "banner" { "banner" } else { "logo" } /> }.into_any(),
                        None => view! { <span class="img-none">"—"</span> }.into_any(),
                    }}
                    <button class="btn small" type="button" on:click=pick>"Choose…"</button>
                    <Show when=move || path().is_some()>
                        <button class="x" type="button" aria-label="Remove" on:click=move |_| set(None)>"✕"</button>
                    </Show>
                </div>
                <span class="inherit">{move || path().unwrap_or_else(|| hint.to_string())}</span>
            </div>
        }
    };
    view! {
        <section class="group"><h3>"Branding"</h3>
            <p class="note gap-below">"Read at build from the template a package names, so a change here reaches every package of the template at its next build. Images are copied into the template's branding folder."</p>
            <div class="grid">
                {company_name}
                <div class="field" data-key="branding.accent_color"><label>"Fluent accent colour"</label>
                    <div class="img-pick">
                        <input type="color" aria-label="Pick the accent colour"
                            prop:value=move || { let a = accent(); if a.len() == 7 { a } else { "#0b5cad".into() } }
                            on:change=move |ev| set_accent(event_target_value(&ev).to_ascii_uppercase()) />
                        <input type="text" class="mono" aria-label="Fluent accent colour" placeholder="Not set: the toolkit's"
                            prop:value=accent on:change=move |ev| set_accent(event_target_value(&ev)) />
                    </div></div>
                {image("icon", "Logo", "Not set: the application's icon")}
                {image("icon_dark", "Logo (dark mode)", "Not set: the logo")}
                {image("banner", "Banner (Classic, 450×50)", "Not set: the toolkit's")}
            </div>
        </section>
    }
}

/// The template's own `Invoke-AppDeployToolkit.ps1`, in the editor.
fn script(tp: Tp) -> impl IntoView {
    let c = tp.c;
    let text = RwSignal::new(None::<String>);
    let problems = RwSignal::new(Vec::<String>::new());
    // The mark of the script as read or last saved here; a save names it. In the window's
    // state, as a save on Ctrl+S or on closing the window (`Ctx::flush`) moves it on too.
    let mark = c.template_mark;
    // A save was refused: someone else saved the script since it was read here.
    let conflict = c.template_conflict;
    conflict.set(false);
    // A save is on its way; the next one waits for it, so it names the newest mark.
    let saving = c.template_saving;
    // "saved", "saving…" or "not saved", as for NOTES.md.
    let state = RwSignal::new("saved");
    let has = move || tp.open.with(|o| o.as_ref().is_some_and(|o| o.has_script));
    let get = move |create: bool| {
        let (Some(company), name) = (tp.company_name(), name_of(tp)) else {
            return;
        };
        spawn_local(async move {
            match api::call::<Option<TemplateScript>>(
                "template_script_get",
                json!({ "company": company, "name": name, "create": create }),
            )
            .await
            {
                Ok(s) => {
                    mark.try_set_value(s.as_ref().map(|s| s.mark.clone()));
                    conflict.try_set(false);
                    state.try_set("saved");
                    text.try_set(s.map(|s| s.text));
                    if create {
                        tp.load(name);
                    }
                }
                // It stays until it is closed: the usual reason is that the toolkit has not
                // been fetched yet, and a note gone in three seconds reads as nothing happening.
                Err(e) => c.fail(e),
            }
        });
    };
    // Writes `t` as the script of template `name`; the editor may be gone by the answer.
    let write = move |company: String, name: String, t: String| {
        spawn_local(async move {
            while saving.try_get_value() == Some(true) {
                crate::state::pause(25).await;
            }
            if conflict.try_get_untracked() == Some(true) {
                return;
            }
            saving.try_set_value(true);
            let read_as = mark.try_get_value().flatten();
            let r = api::call::<ScriptSaved>(
                "template_script_save",
                json!({ "company": company, "name": name, "text": t, "read_as": read_as }),
            )
            .await;
            saving.try_set_value(false);
            match r {
                Ok(s) => {
                    mark.try_set_value(Some(s.mark));
                    problems.try_set(s.problems);
                    state.try_set("saved");
                }
                Err(e) if changed_elsewhere(&e) => {
                    conflict.try_set(true);
                    state.try_set("not saved");
                }
                Err(e) => {
                    state.try_set("not saved");
                    c.fail(e);
                }
            }
        });
    };
    let save = move |t: String| {
        let (Some(company), name) = (tp.company_name(), name_of(tp)) else {
            return;
        };
        write(company, name, t);
    };
    // Saved a moment after typing stops. The text waits here with the template it belongs
    // to, so leaving the tab or Settings within that moment still saves it.
    // In the window's state, so closing the window saves it too (`Ctx::flush`).
    let pending = c.template_pending;
    let typed = RwSignal::new(0u32);
    let on_change = move |t: String| {
        // After a refused save nothing more is saved: the text stays on screen until Reload.
        if conflict.get_untracked() {
            pending.set_value(None);
            state.set("not saved");
            return;
        }
        let (Some(company), name) = (tp.company_name(), name_of(tp)) else {
            return;
        };
        pending.set_value(Some((company, name, t)));
        state.set("saving…");
        let n = typed.get_untracked() + 1;
        typed.set(n);
        set_timeout(
            move || {
                if typed.try_get_untracked() != Some(n) {
                    return;
                }
                match pending.try_update_value(Option::take) {
                    Some(Some((company, name, t))) => write(company, name, t),
                    // Saved meanwhile with the rest (Ctrl+S); a failure was said there.
                    _ => {
                        if conflict.try_get_untracked() != Some(true) {
                            state.try_set("saved");
                        }
                    }
                }
            },
            std::time::Duration::from_millis(800),
        );
    };
    on_cleanup(move || {
        if let Some(Some((company, name, t))) = pending.try_update_value(Option::take) {
            write(company, name, t);
        }
        // The refused text goes with the editor; Ctrl+S no longer has it to report.
        conflict.try_set(false);
    });
    let remove = move |_| {
        c.confirm_final(
            "Use the toolkit's script",
            "The template's own Invoke-AppDeployToolkit.ps1 is deleted; packages of the template get the toolkit's again at their next build.",
            "Delete the script",
            move || {
                // Text still waiting would bring the script back.
                pending.set_value(None);
                save(String::new());
                text.set(None);
                tp.load(name_of(tp));
            },
        );
    };
    view! {
        <h4 class="script-head">"Script skeleton"
            <span class="save-state" hidden=move || text.with(Option::is_none)>
                // A refused save (here or on Ctrl+S) leaves the text unsaved whatever was said.
                {move || if conflict.get() { "not saved" } else { state.get() }}</span></h4>
        <p class="note gap-below">"adtwrap writes each package's steps into the three deployment functions and the $adtSession block of this script. Everything else in it, such as a company header or extra functions, is kept as written."</p>
        {move || conflict.get().then(|| conflict_line(move || get(false)))}
        {move || match (has(), text.get()) {
            (false, _) => view! {
                <button class="btn small" type="button" on:click=move |_| get(true)>"Customise the script…"</button>
            }.into_any(),
            (true, None) => view! {
                <button class="btn small" type="button" on:click=move |_| get(false)>"Edit the script"</button>
                " "
                <button class="btn small ghost" type="button" on:click=remove>"Use the toolkit's…"</button>
            }.into_any(),
            (true, Some(t)) => view! {
                <CodeEditor value=Signal::stored(t) read_only=Signal::stored(false) on_change=on_change height="420px" />
                {move || problems.get().into_iter().map(|p| view! { <p class="warn-text">{p}</p> }).collect_view()}
                <div class="row-actions">
                    <button class="btn small" type="button" on:click=move |_| text.set(None)>"Close the editor"</button>
                    <button class="btn small ghost" type="button" on:click=remove>"Use the toolkit's…"</button>
                </div>
            }.into_any(),
        }}
    }
}

// ------------------------------------------------------------------------------ General

/// The Template box at the top of General: which template the package took, another to
/// take, and the package saved as a new one.
pub fn template_box() -> impl IntoView {
    let c = ctx();
    let company = c
        .open
        .with_untracked(|o| o.as_ref().map(|o| o.company.clone()));
    let list = RwSignal::new(Vec::<crate::dto::TemplateEntry>::new());
    let problem = RwSignal::new(None::<String>);
    let writable = RwSignal::new(true);
    let company1 = company.clone();
    let load_list = move || {
        let Some(name) = company1.clone() else { return };
        spawn_local(async move {
            if let Ok(v) = api::call::<CompanyView>("company_get", json!({ "name": name })).await {
                list.try_set(v.template_info);
                problem.try_set(v.templates_problem);
                writable.try_set(v.writable);
            }
        });
    };
    load_list();
    let current = move || {
        c.project
            .with(|p| p.as_ref().and_then(|p| p.template.clone()))
    };
    let description = move || {
        let cur = current()?;
        list.with(|l| {
            l.iter()
                .find(|t| t.name == cur)
                .and_then(|t| t.description.clone())
        })
    };
    let company2 = company.clone();
    let choose = move |name: String| {
        let Some(company) = company2.clone() else {
            c.say("The package is not in a company folder");
            return;
        };
        choose_template(c, company, name);
    };
    let choose2 = choose.clone();
    let save_as = RwSignal::new(None::<String>);
    let company3 = company.clone();
    let save_template = move || {
        let Some(name) = save_as
            .get_untracked()
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
        else {
            return;
        };
        let (Some(company), Some(p)) = (company3.clone(), c.project.get_untracked()) else {
            return;
        };
        let settings = TemplateSettings::capture(&p);
        spawn_local(async move {
            match api::call::<CompanyView>(
                "template_create",
                json!({ "company": company, "name": name, "settings": settings }),
            )
            .await
            {
                Ok(v) => {
                    list.set(v.template_info);
                    save_as.set(None);
                    c.note(format!(
                        "Saved as template {name}; Settings > Templates has it"
                    ));
                }
                Err(e) => c.say(e),
            }
        });
    };
    let save_template2 = save_template.clone();
    // Only whether the name is asked for shapes the view, so typing keeps the focus.
    let saving = Memo::new(move |_| save_as.with(Option::is_some));
    view! {
        <section class="group tpl-box" data-key="template">
            <h3>"Template"</h3>
            <div class="row-actions" style="margin-top:0">
                <select aria-label="Template" style="min-width:240px" prop:disabled=move || c.read_only()
                    on:change=move |ev| choose(event_target_value(&ev))>
                    <option value="" selected=move || current().is_none() disabled>"Company default"</option>
                    <option value=BUILTIN selected=move || current().as_deref() == Some(BUILTIN)>"None (the toolkit's own)"</option>
                    {move || list.get().into_iter().map(|t| {
                        let n = t.name.clone();
                        let label = if t.is_default { format!("{} (default)", t.name) } else { t.name.clone() };
                        view! { <option value=t.name.clone() selected=move || current().as_deref() == Some(n.as_str())>{label}</option> }
                    }).collect_view()}
                </select>
                <button class="btn small" type="button" title="Take the template's settings again, as it is now"
                    prop:disabled=move || c.read_only() || current().is_none_or(|n| n == BUILTIN)
                    on:click=move |_| if let Some(n) = current() { choose2(n) }>"Apply again"</button>
                <button class="btn small" type="button" prop:disabled=move || c.read_only() || !writable.get()
                    title=move || (!writable.get()).then_some("The company's templates are read-only for you: its folder does not let you write in .adtwrap")
                    on:click=move |_| save_as.set(Some(String::new()))>"Save as template…"</button>
                <button class="btn small ghost" type="button" on:click=move |_| {
                    c.view.set(View::Settings);
                    c.settings_tab.set(crate::settings::Tab::Templates);
                }>"Edit templates"</button>
            </div>
            {move || problem.get().map(|p| view! { <p class="err-text gap-above" role="alert">{format!("The templates cannot be read: {p}")}</p> })}
            <p class="hint" style="margin:6px 0 0">{move || description().unwrap_or_else(||
                "The template's settings are copied into the package when it is chosen; its branding and files are used at build.".into())}</p>
            {move || saving.get().then(|| view! {
                <div class="row-actions">
                    <input type="text" placeholder="Template name" aria-label="Template name"
                        prop:value=move || save_as.get().unwrap_or_default()
                        on:input=move |ev| save_as.set(Some(event_target_value(&ev)))
                        on:keydown={let s = save_template2.clone(); move |ev| if ev.key() == "Enter" { s() }} />
                    <button class="btn small primary" type="button" on:click={let s = save_template.clone(); move |_| s()}>"Save"</button>
                    <button class="btn small" type="button" on:click=move |_| save_as.set(None)>"Cancel"</button>
                    <span class="inherit">"Deployment, behaviour, Company Portal, config.psd1 and the Pre and Post steps; not the application, files, detection or tests."</span>
                </div>
            })}
        </section>
    }
}

/// Takes template `name` into the open package, after showing what changes.
pub fn choose_template(c: Ctx, company: String, name: String) {
    let previous = c
        .project
        .with_untracked(|p| p.as_ref().and_then(|p| p.template.clone()))
        .filter(|n| n != BUILTIN);
    spawn_local(async move {
        let get = |n: String| {
            let company = company.clone();
            async move {
                api::call::<TemplateView>("template_get", json!({ "company": company, "name": n }))
                    .await
            }
        };
        let new = if name == BUILTIN {
            TemplateSettings::default()
        } else {
            match get(name.clone()).await {
                Ok(t) => t.settings,
                Err(e) => {
                    c.say(e);
                    return;
                }
            }
        };
        // The previous template's steps come out; a template that is gone has none to
        // take out.
        let old = match previous {
            Some(p) => get(p).await.ok().map(|t| t.settings),
            None => None,
        };
        let Some(mut probe) = c.project.get_untracked() else {
            return;
        };
        let changes = new.apply(&mut probe, old.as_ref(), false, |_| false);
        let apply = move |p: &mut Project| {
            new.apply(p, old.as_ref(), false, |_| false);
            p.template = Some(name.clone());
        };
        if changes.is_empty() {
            c.edit_at("template", apply);
            return;
        }
        let keys: Vec<String> = changes
            .iter()
            .map(|ch| ch.key.clone())
            .chain(["template".into()])
            .collect();
        let text = changes
            .iter()
            .map(|ch| {
                if ch.before.is_empty() {
                    format!("{}: {}", ch.key, ch.after)
                } else {
                    format!("{}: {} → {}", ch.key, ch.before, ch.after)
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let n = changes.len();
        let apply = std::sync::Arc::new(std::sync::Mutex::new(Some(apply)));
        c.confirm(
            "Take the template's settings",
            format!("{n} change(s) to the package:\n\n{text}"),
            "Apply",
            move || {
                if let Some(f) = apply.lock().ok().and_then(|mut a| a.take()) {
                    c.edit_keys(keys.clone(), f);
                }
            },
        );
    });
}
