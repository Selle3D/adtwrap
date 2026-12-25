//! Company templates: the Templates tab in Settings, where they are made, and the
//! Template box in General, where a package takes one.
//!
//! A template's settings are copied into a package when it is chosen, so the package
//! stands on its own; the branding and the files in the template folder are read at
//! build from the template the package names.

use adtwrap_types::{Action, DeploymentKind, ParamValue, Phase, Project, TemplateSettings};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};

use crate::api;
use crate::config_table::{config_table, with_key};
use crate::docfile::{self, DocFile, changed_elsewhere, conflict_line};
use crate::dto::{CompanyView, ExtensionsView, Snippets, TemplateView};
use crate::settings::{Kind, ON_OFF, Spec, parsed, shown};
use crate::state::{Ctx, Refresh, View, ctx};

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
        key: "deployment.hard_reboot_exit_codes",
        label: "Hard restart codes",
        kind: Kind::Ints,
        built_in: "1641",
    },
    Spec {
        key: "deployment.retry_exit_codes",
        label: "Retry codes",
        kind: Kind::Ints,
        built_in: "1618, 1602",
    },
    Spec {
        key: "deployment.failure_exit_codes",
        label: "Failure codes",
        kind: Kind::Ints,
        built_in: "none",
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
        key: "behaviour.block_on_pending_reboot",
        label: "Wait for a pending restart",
        kind: Kind::Choice(ON_OFF),
        built_in: "off",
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

const INTUNE: &[Spec] = &[
    Spec {
        key: "intune.max_run_minutes",
        label: "Max run time (minutes)",
        kind: Kind::Number,
        built_in: "60",
    },
    Spec {
        key: "intune.restart",
        label: "Device restart",
        kind: Kind::Choice(crate::delivery::RESTART),
        built_in: "return codes",
    },
    Spec {
        key: "intune.native_detection",
        label: "Intune's own detection rules",
        kind: Kind::Choice(ON_OFF),
        built_in: "off",
    },
];

/// Kept under the template's Intune settings, but every deployment tool gets them.
const REQUIREMENTS: &[Spec] = &[
    Spec {
        key: "intune.min_free_disk_mb",
        label: "Minimum free disk space (MB)",
        kind: Kind::Number,
        built_in: "none",
    },
    Spec {
        key: "intune.min_memory_mb",
        label: "Minimum physical memory (MB)",
        kind: Kind::Number,
        built_in: "none",
    },
    Spec {
        key: "intune.min_processors",
        label: "Minimum logical processors",
        kind: Kind::Number,
        built_in: "none",
    },
    Spec {
        key: "intune.min_cpu_mhz",
        label: "Minimum CPU speed (MHz)",
        kind: Kind::Number,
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
    /// Loads and saves of the open template go one at a time, in the order they were
    /// asked for: the next number to give out, and the one whose turn it is. With `open`
    /// and `conflict` it belongs to the window, not the page: a save still waiting when
    /// the page is left goes through.
    queue: StoredValue<(u64, u64)>,
}

impl Tp {
    /// A place in the queue; [`Tp::wait`] for it, then [`Tp::done`].
    fn place(self) -> u64 {
        let mine = self.queue.get_value().0;
        self.queue.update_value(|q| q.0 += 1);
        mine
    }

    async fn wait(self, place: u64) {
        while self.queue.get_value().1 != place {
            crate::state::pause(25).await;
        }
    }

    fn done(self) {
        self.queue.update_value(|q| q.1 += 1);
    }

    fn company_name(&self) -> Option<String> {
        self.company
            .try_with_untracked(|v| v.as_ref().map(|v| v.name.clone()))
            .flatten()
    }

    fn load(self, name: String) {
        let Some(company) = self.company_name() else {
            return;
        };
        let place = self.place();
        spawn_local(async move {
            self.wait(place).await;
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
            self.done();
        });
    }

    /// Saves the open template with `f` applied. The save names the version it was read as;
    /// when someone else saved the template since, it is refused and no more is saved
    /// until the template is read again (Reload).
    fn change(self, f: impl FnOnce(&mut TemplateSettings) -> Result<(), String> + 'static) {
        let Some(company) = self.company_name() else {
            return;
        };
        let Some(name) = self
            .open
            .with_untracked(|o| o.as_ref().map(|o| o.name.clone()))
        else {
            return;
        };
        let place = self.place();
        spawn_local(async move {
            self.wait(place).await;
            self.save_change(company, name, f).await;
            self.done();
        });
    }

    /// Applied to the template as the save before this one left it, so two changes in quick
    /// succession both stay and neither takes the other for someone else's.
    async fn save_change(
        self,
        company: String,
        name: String,
        f: impl FnOnce(&mut TemplateSettings) -> Result<(), String>,
    ) {
        // Changed while another template was being opened: it is not meant for that one.
        let Some(open) = self.open.get_untracked().filter(|o| o.name == name) else {
            self.c.say(format!(
                "The last change to the template {name} was not saved"
            ));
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
    }

    fn refresh_list(self) {
        let Some(company) = self.company_name() else {
            return;
        };
        spawn_local(async move {
            if let Ok(v) = api::call::<CompanyView>("company_get", json!({ "name": company })).await
            {
                self.company.try_set(Some(v));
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
        open: c.template_open,
        conflict: c.template_conflict,
        queue: c.template_queue,
    };
    // What the page showed last time goes, once a save still under way is done with it.
    let place = tp.place();
    spawn_local(async move {
        tp.wait(place).await;
        tp.open.set(None);
        tp.conflict.set(false);
        tp.done();
    });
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
        if tp.open.with(Option::is_none)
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
            "Move into the template",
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
            {company_functions(c, company)}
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
                            <button class="btn small" type="button" title="A template with nothing set yet" on:click=move |_| create(None, None)>"+ New empty"</button>
                            <button class="btn small" type="button" title="A copy of the template shown, files and all"
                                prop:disabled=move || tp.open.with(Option::is_none)
                                on:click=move |_| create(tp.open.with_untracked(|o| o.as_ref().map(|o| o.name.clone())), None)>"+ Copy of this one"</button>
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
        c.confirm_danger(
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
    let save_config = move |s: String, k: String, v| {
        tp.change(move |t| {
            with_key(&mut t.config, s, k, v);
            Ok(())
        })
    };
    // A removed key is saved to the template at once: the toast's Undo puts it back.
    let set_config = move |s: String, k: String, v: Option<ParamValue>| {
        let old = v
            .is_none()
            .then(|| config.with_untracked(|c| c.get(&s).and_then(|m| m.get(&k)).cloned()))
            .flatten();
        save_config(s.clone(), k.clone(), v);
        if let Some(old) = old {
            let from = name_of(tp);
            tp.c.say_undo_with(format!("{k} removed from the template"), move || {
                if name_of(tp) == from {
                    save_config(s.clone(), k.clone(), Some(old.clone()));
                }
            });
        }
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
                <button class="btn small danger" type="button" title="Delete the template's folder (asks first)" on:click=delete>"Delete…"</button>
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
        <section class="group" data-feature="intune"><h3>"Intune delivery"</h3>
            <p class="note gap-below">"Taken by a package when the template is chosen; the lists only when they have entries. Intune's own detection rules: "{crate::delivery::NATIVE_HINT}</p>
            <div class="grid">{fields(INTUNE)}</div></section>
        // Shared by Intune and Configuration Manager, so not hidden with Intune.
        <section class="group" data-feature="requirements"><h3>"Requirements and dependencies"</h3>
            <p class="note gap-below">"For every deployment tool, taken by a package when the template is chosen; requirement scripts are for Intune only."</p>
            <div class="grid">{fields(REQUIREMENTS)}</div>
            {delivery(tp)}</section>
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
            {template_functions(tp)}
        </section>
    }
}

/// The template's requirement scripts and dependencies.
fn delivery(tp: Tp) -> impl IntoView {
    let b = crate::delivery::Bind {
        get: Signal::derive(move || {
            tp.open.with(|o| {
                o.as_ref()
                    .map(|o| o.settings.intune.clone())
                    .unwrap_or_default()
            })
        }),
        set: Callback::new(move |(_, f): (String, crate::delivery::Edit)| {
            tp.change(move |s| {
                f(&mut s.intune);
                Ok(())
            })
        }),
        read_only: Signal::derive(move || !writable(tp.company).get()),
        live: false,
    };
    crate::delivery::lists(
        b,
        crate::delivery::package_names(tp.company_name(), None),
        "delivery-template-packages",
        true,
    )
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
            // As in a package's steps: a company snippets file that cannot be read is said.
            for p in &s.problems {
                c.say(p.clone());
            }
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
    // The template is saved at once and the package's Undo does not hold it: the toast's
    // Undo puts the step back where it was, in the template it was taken from.
    let remove_step = move |i: usize, removed: Action| {
        let k = kind.get_untracked();
        let from = tp
            .open
            .with_untracked(|o| o.as_ref().map(|o| o.name.clone()));
        edit(Box::new(move |l| {
            if i < l.len() {
                l.remove(i);
            }
        }));
        c.say_undo_with("Step removed from the template", move || {
            if tp
                .open
                .with_untracked(|o| o.as_ref().map(|o| o.name.clone()))
                != from
            {
                c.say("Another template is open; the step was not put back");
                return;
            }
            let back = removed.clone();
            tp.change(move |s| {
                let l = s.actions_mut(k);
                l.insert(i.min(l.len()), back);
                Ok(())
            });
        });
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
                    <button class="btn small ghost" type="button" title="Move earlier" aria-label="Move earlier" on:click=move |_| edit(Box::new(move |l| if i > 0 && l[i - 1].phase == l[i].phase { l.swap(i - 1, i) }))>"↑"</button>
                    <button class="btn small ghost" type="button" title="Move later" aria-label="Move later" on:click=move |_| edit(Box::new(move |l| if i + 1 < l.len() && l[i + 1].phase == l[i].phase { l.swap(i, i + 1) }))>"↓"</button>
                    <button class="x" type="button" aria-label="Remove this step" title="Remove this step" on:click={
                        let removed = a.clone();
                        move |_| remove_step(i, removed.clone())
                    }>"✕"</button>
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
                        <button class="x" type="button" aria-label=format!("Remove the {}", label.to_lowercase()) title=format!("Remove the {}", label.to_lowercase()) on:click=move |_| {
                            let (was, from) = (path(), name_of(tp));
                            set(None);
                            c.say_undo_with(format!("{label} removed from the template"), move || {
                                if name_of(tp) != from {
                                    c.say("Another template is open; the image was not put back");
                                    return;
                                }
                                set(was.clone());
                            });
                        }>"✕"</button>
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
    let Some(company) = tp.company_name() else {
        return ().into_any();
    };
    let has = Signal::derive(move || tp.open.with(|o| o.as_ref().is_some_and(|o| o.has_script)));
    let file = DocFile::Script {
        company,
        template: name_of(tp),
    };
    let spec = docfile::Spec {
        title: "Script skeleton",
        note: "adtwrap writes each package's steps into the three deployment functions and the $adtSession block of this script. Everything else in it, such as a company header or extra functions, is kept as written.",
        create: "Customise the script…",
        edit: "Edit the script",
        remove: "Delete; use the toolkit's…",
        remove_title: "Use the toolkit's script",
        remove_text: "The template's own Invoke-AppDeployToolkit.ps1 is deleted; packages of the template get the toolkit's again at their next build.",
        remove_ok: "Delete the script",
    };
    // Created or removed: the template's file list and its script flag change.
    let after = move |_| tp.load(name_of(tp));
    docfile::editor(
        c,
        file,
        spec,
        has,
        writable(tp.company),
        // As read with the template: a removal before the editor is opened is checked
        // against it.
        Signal::derive(move || {
            tp.open.with(|o| {
                o.as_ref()
                    .map(|o| o.script_mark.clone())
                    .filter(|m| !m.is_empty())
            })
        }),
        (),
        after,
    )
    .into_any()
}

/// Whether this packager may change the company's files; true until the company is read.
fn writable(company: RwSignal<Option<CompanyView>>) -> Signal<bool> {
    Signal::derive(move || company.with(|v| v.as_ref().is_none_or(|v| v.writable)))
}

/// A template's own extension module, below its script: laid over the company's for the
/// packages of the template.
fn template_functions(tp: Tp) -> impl IntoView {
    let Some(company) = tp.company_name() else {
        return ().into_any();
    };
    functions(
        tp.c,
        company,
        Some(name_of(tp)),
        writable(tp.company),
        docfile::Spec {
            title: "Functions for this template",
            note: "Laid over the company's functions for packages that use this template; leave it out to use the company's.",
            create: "Start from the toolkit's example…",
            edit: "Edit",
            remove: "Remove…",
            remove_title: "Remove the template's functions",
            remove_text: "The template's own PSAppDeployToolkit.Extensions.psm1 is deleted. Packages of the template get the company's functions again at their next build (or the toolkit's example when the company has none); steps that call a function only this file had are then reported as unknown commands.",
            remove_ok: "Remove",
        },
    )
    .into_any()
}

/// The company's own extension module, above the templates: the functions every package of
/// the company gets as steps.
fn company_functions(c: Ctx, company: RwSignal<Option<CompanyView>>) -> impl IntoView {
    let name = Memo::new(move |_| company.with(|v| v.as_ref().map(|v| v.name.clone())));
    let writable = writable(company);
    move || {
        name.get().map(|n| {
            view! {
                <section class="group">
                    <h3>"Company functions"</h3>
                    {functions(c, n, None, writable, docfile::Spec {
                            title: "PSAppDeployToolkit.Extensions",
                            note: "Functions every package of this company gets: each build lays this module over the toolkit's, and each function can be used as a step.",
                            create: "Start from the toolkit's example…",
                            edit: "Edit",
                            remove: "Remove…",
                            remove_title: "Remove the company functions",
                            remove_text: "The company's PSAppDeployToolkit.Extensions.psm1 is deleted. Packages get the toolkit's example module again at their next build, unless their template has its own; steps that call one of the company's functions are then reported as unknown commands.",
                            remove_ok: "Remove",
                        })}
                </section>
            }
        })
    }
}

/// An extension module: the functions found in it, where it is, and its editor. A change
/// reads the steps' catalog and the preview again, so a new function is a step at once.
fn functions(
    c: Ctx,
    company: String,
    template: Option<String>,
    writable: Signal<bool>,
    spec: docfile::Spec,
) -> impl IntoView {
    let module = RwSignal::new(None::<ExtensionsView>);
    // For a template: whether the company has a module of its own, which the template's
    // packages get without one.
    let company_has = RwSignal::new(false);
    let file = DocFile::Extensions {
        company: company.clone(),
        template: template.clone(),
    };
    let (co, tpl) = (StoredValue::new(company), StoredValue::new(template));
    let peek = move || {
        spawn_local(async move {
            let (Some(company), Some(template)) = (co.try_get_value(), tpl.try_get_value()) else {
                return;
            };
            if let Ok(m) = api::call::<Option<ExtensionsView>>(
                "extensions_get",
                json!({ "company": company, "template": template, "create": false }),
            )
            .await
            {
                module.try_set(m);
            }
            if template.is_some()
                && let Ok(m) = api::call::<Option<ExtensionsView>>(
                    "extensions_get",
                    json!({ "company": company, "template": None::<String>, "create": false }),
                )
                .await
            {
                company_has.try_set(m.is_some());
            }
        });
    };
    // Read now, and again when the window comes back: a colleague may have changed it.
    Effect::new(move |_| {
        c.refreshed.track();
        peek();
    });
    let after = move |v: Option<Value>| {
        let m = v.and_then(|v| serde_json::from_value::<ExtensionsView>(v).ok());
        let changed = module
            .with_untracked(|old| old.as_ref().map(|o| &o.mark) != m.as_ref().map(|m| &m.mark));
        module.set(m);
        if changed {
            c.load_catalog();
            spawn_local(async move { c.refresh_preview(Refresh::External).await });
        }
    };
    let exists = Signal::derive(move || module.with(Option::is_some));
    let for_template = tpl.with_value(Option::is_some);
    let list = move || {
        module.with(|m| match m {
            None if for_template => {
                view! { <p class="note">"None of its own."</p> }.into_any()
            }
            None => view! { <p class="note">"None yet: packages get the toolkit's example module, which has no functions of its own."</p> }.into_any(),
            Some(m) if m.functions.is_empty() => {
                view! { <p class="note">"No functions in it yet."</p> }.into_any()
            }
            Some(m) => view! {
                <ul class="fn-list">{m.functions.iter().map(|f| view! {
                    <li><span class="mono">{f.name.clone()}</span>
                        {f.synopsis.clone().map(|s| view! { <small>{s}</small> })}</li>
                }).collect_view()}</ul>
            }
            .into_any(),
        })
    };
    // Which module a package of the template gets.
    let gets = move || {
        for_template.then(|| {
            let text = match (module.with(Option::is_some), company_has.get()) {
                (true, _) => "Packages of this template get these functions.",
                (false, true) => "Packages of this template get the company's functions.",
                (false, false) => "Packages of this template get the toolkit's example module: neither the template nor the company has functions.",
            };
            view! { <p class="hint">{text}</p> }
        })
    };
    let path = move || module.with(|m| m.as_ref().map(|m| m.path.clone()));
    let show = move |_| {
        if let Some(p) = path() {
            spawn_local(async move {
                if let Err(e) = api::run("show_in_explorer", json!({ "path": p })).await {
                    c.fail(e);
                }
            });
        }
    };
    let seen = Signal::derive(move || module.with(|m| m.as_ref().map(|m| m.mark.clone())));
    let info = view! {
        {gets}
        {list}
        {move || path().map(|p| view! {
            <p class="hint inline-row fn-path"><span class="mono grow">{p}</span>
                <button class="btn small" type="button" on:click=show>"Show in Explorer"</button></p>
        })}
    };
    docfile::editor(c, file, spec, exists, writable, seen, info, after)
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
                <button class="btn small" type="button" title="Settings, Templates" on:click=move |_| {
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
                    <button class="btn small primary" type="button" on:click={let s = save_template.clone(); move |_| s()}>"Save template"</button>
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
            format!("Apply {n} change(s)"),
            move || {
                if let Some(f) = apply.lock().ok().and_then(|mut a| a.take()) {
                    c.edit_keys(keys.clone(), f);
                }
            },
        );
    });
}
