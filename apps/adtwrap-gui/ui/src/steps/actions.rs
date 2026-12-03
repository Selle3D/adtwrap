//! 3 Actions: the steps of Install, Uninstall and Repair, in Pre, Main and Post lanes.

use adtwrap_types::{Action, DeploymentKind, InstallAs, ParamInfo, ParamValue, Phase};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::{diagnostics, head, per_user, prereqs};
use crate::api;
use crate::dto::{RegImport, Snippet, Snippets};
use crate::editor::CodeEditor;
use crate::state::{Ctx, Step, ctx};

const LANES: [(Phase, &str); 3] = [
    (Phase::Pre, "Pre"),
    (Phase::Main, "Main"),
    (Phase::Post, "Post"),
];

fn get<T>(c: Ctx, kind: DeploymentKind, i: usize, f: impl FnOnce(&Action) -> T) -> Option<T> {
    c.project
        .with(|p| p.as_ref().and_then(|p| p.actions(kind).get(i)).map(f))
}

/// Edits step `i`; `field` names what changes, as in `install[3].params.Path`.
fn set(c: Ctx, kind: DeploymentKind, i: usize, field: &str, f: impl FnOnce(&mut Action)) {
    set_fields(c, kind, i, &[field], f);
}

/// Like [`set`], for an edit that changes several fields of the step.
fn set_fields(
    c: Ctx,
    kind: DeploymentKind,
    i: usize,
    fields: &[&str],
    f: impl FnOnce(&mut Action),
) {
    let keys = fields
        .iter()
        .map(|field| format!("{}[{i}].{field}", kind.key()));
    c.edit_keys(keys, |p| {
        if let Some(a) = p.actions_mut(kind).get_mut(i) {
            f(a);
        }
    });
}

fn param_info(c: Ctx, command: &str, name: &str) -> Option<ParamInfo> {
    c.catalog.with(|cat| {
        cat.as_ref()?
            .commands
            .iter()
            .find(|k| k.name.eq_ignore_ascii_case(command))?
            .param(name)
            .cloned()
    })
}

/// Whether `command` is a function of the company's (or its template's) extension module.
fn from_company(c: Ctx, command: &str) -> bool {
    c.catalog.with(|cat| {
        cat.as_ref().is_some_and(|cat| {
            cat.commands
                .iter()
                .any(|k| k.name.eq_ignore_ascii_case(command) && is_company(k))
        })
    })
}

fn is_company(k: &adtwrap_types::CommandInfo) -> bool {
    k.origin.as_deref() == Some("extensions")
}

/// The badge of a company function.
fn company_badge() -> impl IntoView {
    view! { <span class="badge from" title="A function of the company's PSAppDeployToolkit.Extensions module">"Company"</span> }
}

pub fn view() -> impl IntoView {
    let c = ctx();
    let kind = RwSignal::new(DeploymentKind::Install);
    let sel = RwSignal::new(None::<usize>);
    // The prerequisite picked, on the Install and Repair tabs; a step and a prerequisite are
    // not picked at the same time.
    let psel = RwSignal::new(None::<usize>);
    Effect::new(move |_| {
        if sel.get().is_some() {
            psel.set(None);
        }
    });
    Effect::new(move |_| {
        let id = sel
            .get()
            .map(|i| format!("{}[{i}]", kind.get().key()))
            .or_else(|| psel.get().map(|i| format!("prerequisites[{i}]")));
        c.span.set(id);
    });
    // A problem picked elsewhere (`install[3].params.Path`) selects its step.
    Effect::new(move |_| {
        let location = c.target.get();
        if let Some((k, i)) = location.as_deref().and_then(target) {
            kind.set(k);
            sel.set(i);
        } else if let Some(i) = location.as_deref().and_then(prereqs::target) {
            kind.set(DeploymentKind::Install);
            sel.set(None);
            psel.set(i);
        }
    });

    let count = move |k: DeploymentKind| {
        c.project
            .with(|p| p.as_ref().map_or(0, |p| p.actions(k).len()))
    };
    let tabs = DeploymentKind::ALL
        .iter()
        .map(|k| {
            let k = *k;
            view! {
                <button type="button" aria-pressed=move || (kind.get() == k).to_string()
                    on:click=move |_| { kind.set(k); sel.set(None); psel.set(None); }>
                    {k.psadt()}
                    <span class="count" class:zero=move || count(k) == 0>{move || count(k)}</span>
                </button>
            }
        })
        .collect_view();

    let lane = move |phase: Phase, title: &'static str| {
        let cards = move || {
            let k = kind.get();
            let list: Vec<(usize, Action)> = c.project.with(|p| {
                p.as_ref().map_or(Vec::new(), |p| {
                    p.actions(k)
                        .iter()
                        .cloned()
                        .enumerate()
                        .filter(|(_, a)| a.phase == phase)
                        .collect()
                })
            });
            list.into_iter().map(|(i, a)| {
                let label = a.command.clone().unwrap_or_else(|| "Inline script".into());
                view! {
                    <div class="card" role="button" tabindex="0" aria-current=move || (sel.get() == Some(i)).to_string()
                        on:click=move |_| sel.set(Some(i))
                        on:keydown=move |ev| if ev.key() == "Enter" || ev.key() == " " { ev.prevent_default(); sel.set(Some(i)) }>
                        <div class="row">
                            <span class="cmd">{label.clone()}</span>
                            {from_company(c, &label).then(company_badge)}
                            {(!a.enabled).then(|| view! { <span class="badge">"disabled"</span> })}
                            {a.condition.is_some().then(|| view! { <span class="badge kind">"if"</span> })}
                            {a.continue_on_error.then(|| view! { <span class="badge">"continue on error"</span> })}
                            {a.hides_arguments().then(|| view! { <span class="badge">"hidden arguments"</span> })}
                            {a.variant.clone().filter(|v| !v.trim().is_empty()).map(|v| view! {
                                <span class="badge kind" title="Runs only where this variant applies">{v}</span>
                            })}
                        </div>
                        {a.description.clone().map(|d| view! { <div class="desc">{d}</div> })}
                    </div>
                }
            }).collect_view()
        };
        let add = move |_| {
            let k = kind.get_untracked();
            let mut n = 0;
            c.edit(|p| {
                let list = p.actions_mut(k);
                // After the last step of this phase, so lanes stay in order in the file.
                let at = list.iter().rposition(|a| a.phase == phase).map_or_else(
                    || {
                        list.iter()
                            .position(|a| ord(a.phase) > ord(phase))
                            .unwrap_or(list.len())
                    },
                    |i| i + 1,
                );
                list.insert(
                    at,
                    Action {
                        phase,
                        ..Action::default()
                    },
                );
                n = at;
            });
            sel.set(Some(n));
        };
        let in_lane = move || {
            let k = kind.get();
            c.project.with(|p| {
                p.as_ref().map_or(0, |p| {
                    p.actions(k).iter().filter(|a| a.phase == phase).count()
                })
            })
        };
        // Every step of the lane at once: asked first, and Undo brings them back.
        let clear = move |_| {
            let k = kind.get_untracked();
            let n = in_lane();
            let what = format!("{}-{}", title, k.psadt());
            c.confirm(
                format!("Remove the {what} steps"),
                format!("All {n} step(s) in {what} are removed."),
                format!("Remove {n} step(s)"),
                move || {
                    sel.set(None);
                    c.remove(format!("{n} {what} step(s) removed"), |p| {
                        p.actions_mut(k).retain(|a| a.phase != phase)
                    });
                },
            );
        };
        view! {
            <div class="lane">
                <header><b>{title}</b><span class="spacer"></span>
                    <Show when=move || { in_lane() > 1 }>
                        <button class="btn small danger" type="button" title="Remove every step in this lane (asks first)" prop:disabled=move || c.read_only() on:click=clear>"Clear"</button>
                    </Show>
                    <button class="btn small" type="button" prop:disabled=move || c.read_only() on:click=add>"+ Step"</button>
                </header>
                {cards}
            </div>
        }
    };

    // Only a new selection rebuilds the editor; edits to the step must not, or the field
    // being typed in would lose focus.
    let current = Memo::new(move |_| {
        let k = kind.get();
        sel.get()
            .filter(|i| get(c, k, *i, |_| ()).is_some())
            .map(|i| (k, i))
    });
    let editor = move || current.get().map(|(k, i)| action_editor(c, k, i, sel));
    // Install and Repair run the prerequisites; Uninstall leaves them.
    let runs_prereqs = move || kind.get() != DeploymentKind::Uninstall;
    let pcurrent = Memo::new(move |_| {
        psel.get().filter(|i| {
            runs_prereqs()
                && c.project
                    .with(|p| p.as_ref().is_some_and(|p| *i < p.prerequisites.len()))
        })
    });
    let prereq_editor = move || pcurrent.get().map(|i| prereqs::editor(c, i, psel));

    // Snippets and the .reg import add a step to the deployment type on screen.
    let snippets = RwSignal::new(Vec::<Snippet>::new());
    spawn_local(async move {
        match api::call::<Snippets>("snippets", api::None {}).await {
            Ok(s) => {
                for p in &s.problems {
                    c.say(p.clone());
                }
                snippets.set(s.snippets);
            }
            Err(e) => c.say(e),
        }
    });
    let insert = move |action: Action| {
        // The .reg import inserts after awaiting; the step may be gone by then.
        let Some(k) = kind.try_get_untracked() else {
            return;
        };
        let phase = action.phase;
        let mut at = 0;
        c.edit(|p| {
            let list = p.actions_mut(k);
            at = list.iter().rposition(|a| a.phase == phase).map_or_else(
                || {
                    list.iter()
                        .position(|a| ord(a.phase) > ord(phase))
                        .unwrap_or(list.len())
                },
                |i| i + 1,
            );
            list.insert(at, action);
        });
        sel.set(Some(at));
    };
    let pick_snippet = move |ev: leptos::ev::Event| {
        let v = event_target_value(&ev);
        // The picker shows its prompt again, ready for the next one.
        event_target::<web_sys::HtmlSelectElement>(&ev).set_value("");
        if let Some(name) = v.strip_prefix("fn:") {
            insert(Action {
                command: Some(name.to_string()),
                ..Action::default()
            });
        } else if let Ok(i) = v.parse::<usize>()
            && let Some(s) = snippets.with_untracked(|l| l.get(i).cloned())
        {
            insert(s.action);
        }
    };
    // A package running as SYSTEM asks where the HKCU part of a .reg file goes: the
    // per-user part, or every profile now.
    let reg_choice = RwSignal::new(None::<(String, String, RegImport)>);
    let insert_reg = move |name: &str, script: String| {
        if !script.trim().is_empty() {
            insert(per_user::machine_step(name, script));
        }
    };
    // A .reg file picked, or dropped on the window while this step is open.
    let import_path = move |path: String| {
        spawn_local(async move {
            let as_user = c.project.with_untracked(|p| {
                p.as_ref()
                    .is_some_and(|p| p.deployment.install_as == InstallAs::User)
            });
            let Some(k) = kind.try_get_untracked() else {
                return;
            };
            // A package running as the user writes HKCU itself; the per-user part only
            // belongs to installing, so uninstall and repair keep every profile.
            let mode = if as_user {
                "current-user"
            } else if k == DeploymentKind::Install {
                "per-user"
            } else {
                "all-users"
            };
            let name = per_user::file_name(&path);
            match api::call::<RegImport>(
                "reg_to_powershell",
                json!({ "path": path.clone(), "mode": mode }),
            )
            .await
            {
                Ok(r) if r.per_user.is_empty() => {
                    c.log(format!("Imported {name} into a Post step of {}", k.psadt()));
                    insert_reg(&name, r.script)
                }
                Ok(r) => {
                    reg_choice.try_set(Some((path, name, r)));
                }
                Err(e) => c.say(e),
            }
        });
    };
    let import_reg = move |_| {
        spawn_local(async move {
            if let Ok(Some(path)) =
                api::call::<Option<String>>("pick_file", json!({ "kind": "reg" })).await
            {
                import_path(path);
            }
        });
    };
    Effect::new(move |_| {
        if let Some(path) = c.dropped.get() {
            c.dropped.set(None);
            import_path(path);
        }
    });
    let to_per_user = move |_| {
        if let Some((_, name, r)) = reg_choice.get_untracked() {
            reg_choice.set(None);
            // The values to the per-user part, the machine keys into a step here.
            let values = RegImport {
                script: String::new(),
                per_user: r.per_user,
            };
            per_user::take_reg(c, &name, values);
            insert_reg(&name, r.script);
        }
    };
    let to_profiles = move |_| {
        let Some((path, name, _)) = reg_choice.get_untracked() else {
            return;
        };
        reg_choice.set(None);
        spawn_local(async move {
            match api::call::<RegImport>(
                "reg_to_powershell",
                json!({ "path": path, "mode": "all-users" }),
            )
            .await
            {
                Ok(r) => {
                    c.log(format!("Imported {name} for every profile now"));
                    insert_reg(&name, r.script)
                }
                Err(e) => c.say(e),
            }
        });
    };
    let reg_question = move || {
        reg_choice.with(|r| {
            r.as_ref().map(|(_, name, r)| {
                let text = format!(
                    "{} value(s) in {name} are under HKEY_CURRENT_USER. The package installs as SYSTEM, so they have to be written into each user's profile.",
                    r.per_user.len()
                );
                view! {
                    <section class="group">
                        <h3>"Values for the user"</h3>
                        <p class="note">{text}</p>
                        <div class="row-actions">
                            <button class="btn primary" type="button" on:click=to_per_user>"Per user (Active Setup, recommended)"</button>
                            <button class="btn" type="button" on:click=to_profiles>"Every profile now"</button>
                            <button class="btn" type="button" on:click=move |_| reg_choice.set(None)>"Cancel"</button>
                        </div>
                        <p class="note">"Per user: every user gets them once, the signed-in user during the install and everyone else at their next logon, also users who sign in for the first time later. Every profile now: Invoke-ADTAllUsersRegistryAction writes them into the profiles on the computer during the install; later users get nothing."</p>
                    </section>
                }
            })
        })
    };
    // The company's functions first, as steps of their own.
    let company_group = move || {
        let names: Vec<(String, String)> = c.catalog.with(|cat| {
            cat.as_ref()
                .map(|cat| {
                    cat.commands
                        .iter()
                        .filter(|k| is_company(k))
                        .map(|k| (k.name.clone(), k.synopsis.clone().unwrap_or_default()))
                        .collect()
                })
                .unwrap_or_default()
        });
        (!names.is_empty()).then(|| {
            view! {
                <optgroup label="Company functions">
                    {names.into_iter().map(|(n, syn)| view! {
                        <option value=format!("fn:{n}") title=syn>{n.clone()}</option>
                    }).collect_view()}
                </optgroup>
            }
        })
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
                    view! {
                        <optgroup label=g>
                            {items.into_iter().map(|(i, t)| view! { <option value=i.to_string()>{t}</option> }).collect_view()}
                        </optgroup>
                    }
                })
                .collect_view()
        })
    };

    view! {
        {head("Actions", "Each deployment type runs its Pre, Main and Post steps in order. Pick a step to edit it; the script on the right marks its lines.")}
        {diagnostics(Step::Actions)}
        <div style="display:flex;gap:10px;align-items:center;flex-wrap:wrap;margin-bottom:12px">
            <div class="seg" role="group" aria-label="Deployment type">{tabs}</div>
            <span class="spacer"></span>
            <select aria-label="Insert a snippet" prop:disabled=move || c.read_only() prop:value="" on:change=pick_snippet>
                <option value="" selected=true>"Insert snippet…"</option>
                {company_group}
                {groups}
            </select>
            <button class="btn" type="button" prop:disabled=move || c.read_only() on:click=import_reg>"Import .reg…"</button>
        </div>
        {reg_question}
        <datalist id="adt-commands">
            {move || c.catalog.with(|cat| cat.as_ref().map(|cat| {
                let (company, toolkit): (Vec<_>, Vec<_>) = cat.commands.iter().partition(|k| is_company(k));
                company.into_iter().chain(toolkit).map(|k| {
                    let label = match (is_company(k), k.synopsis.clone()) {
                        (true, Some(s)) => format!("Company · {s}"),
                        (true, None) => "Company".to_string(),
                        (false, s) => s.unwrap_or_default(),
                    };
                    view! { <option value=k.name.clone()>{label}</option> }
                }).collect_view()
            }))}
        </datalist>
        <div class="lanes">
            <Show when=runs_prereqs>{prereqs::lane(c, psel, sel)}</Show>
            {LANES.iter().map(|(ph, t)| lane(*ph, t)).collect_view()}
        </div>
        {editor}
        {prereq_editor}
    }
}

/// The deployment type and step a diagnostic location points at.
fn target(location: &str) -> Option<(DeploymentKind, Option<usize>)> {
    DeploymentKind::ALL.iter().find_map(|k| {
        let rest = location.strip_prefix(k.key())?;
        if rest.is_empty() {
            return Some((*k, None));
        }
        let n = rest.strip_prefix('[')?.split(']').next()?.parse().ok()?;
        Some((*k, Some(n)))
    })
}

fn action_editor(
    c: Ctx,
    k: DeploymentKind,
    i: usize,
    sel: RwSignal<Option<usize>>,
) -> impl IntoView {
    let is_script = Memo::new(move |_| get(c, k, i, |a| a.script.is_some()).unwrap_or(false));
    let can_hide = Memo::new(move |_| get(c, k, i, |a| a.can_hide_arguments()).unwrap_or(false));
    let command = Memo::new(move |_| {
        get(c, k, i, |a| a.command.clone().unwrap_or_default()).unwrap_or_default()
    });
    let len = move || {
        c.project
            .with(|p| p.as_ref().map_or(0, |p| p.actions(k).len()))
    };
    let variant_names = Memo::new(move |_| {
        c.project.with(|p| {
            p.as_ref().map_or(Vec::new(), |p| {
                p.variants
                    .iter()
                    .map(|v| v.name.clone())
                    .filter(|n| !n.trim().is_empty())
                    .collect::<Vec<_>>()
            })
        })
    });
    let step_variant = Memo::new(move |_| {
        get(c, k, i, |a| a.variant.clone())
            .flatten()
            .unwrap_or_default()
    });
    let show_variant = Memo::new(move |_| {
        !variant_names.with(Vec::is_empty) || !step_variant.with(String::is_empty)
    });
    let mv = move |to: usize| {
        c.edit(|p| {
            let list = p.actions_mut(k);
            if to < list.len() {
                let a = list.remove(i);
                list.insert(to, a);
            }
        });
        sel.set(Some(to));
    };
    let synopsis = move || {
        let cmd = command.get();
        c.catalog.with(|cat| {
            cat.as_ref()?
                .commands
                .iter()
                .find(|x| x.name.eq_ignore_ascii_case(&cmd))?
                .synopsis
                .clone()
        })
    };

    let body = move || {
        if is_script.get() {
            view! {
                <div class="field wide mt-10">
                    <label>"PowerShell"</label>
                    <CodeEditor
                        value=Signal::derive(move || get(c, k, i, |a| a.script.clone().unwrap_or_default()).unwrap_or_default())
                        read_only=Signal::derive(move || c.read_only())
                        on_change=move |v| set(c, k, i, "script", |a| a.script = Some(v)) />
                </div>
            }
            .into_any()
        } else {
            view! {
                <div class="grid mt-10">
                    <div class="field wide">
                        <label>"Command"</label>
                        <input type="text" class="mono" list="adt-commands" aria-label="Command" placeholder="Start-ADTMsiProcess"
                            prop:value=move || command.get()
                            prop:readOnly=move || c.read_only()
                            on:input=move |ev| { let v = event_target_value(&ev); set(c, k, i, "command", |a| a.command = (!v.trim().is_empty()).then_some(v)) } />
                        <span class="inherit">{move || from_company(c, &command.get()).then(company_badge)}" "{synopsis}</span>
                    </div>
                </div>
                {move || params(c, k, i, command.get())}
                {installer_options(c, k, i)}
                {msi_options(c, k, i)}
            }
            .into_any()
        }
    };

    view! {
        <section class="group" style="margin-top:14px" data-key=format!("{}[{i}]", k.key())>
            <h3>{format!("{} step {}", k.psadt(), i + 1)}</h3>
            <div class="grid">
                <div class="field wide">
                    <label>"Description"</label>
                    <input type="text" aria-label="Description"
                        prop:value=move || get(c, k, i, |a| a.description.clone().unwrap_or_default()).unwrap_or_default()
                        prop:readOnly=move || c.read_only()
                        on:input=move |ev| { let v = event_target_value(&ev); set(c, k, i, "description", |a| a.description = (!v.trim().is_empty()).then_some(v)) } />
                </div>
                <div class="field">
                    <label>"Phase"</label>
                    <select aria-label="Phase" prop:disabled=move || c.read_only()
                        on:change=move |ev| {
                            let v = event_target_value(&ev);
                            let ph = match v.as_str() { "pre" => Phase::Pre, "post" => Phase::Post, _ => Phase::Main };
                            set(c, k, i, "phase", |a| a.phase = ph);
                        }>
                        {LANES.iter().map(|(ph, t)| {
                            let ph = *ph;
                            let v = match ph { Phase::Pre => "pre", Phase::Main => "main", Phase::Post => "post" };
                            view! { <option value=v selected=move || get(c, k, i, |a| a.phase == ph).unwrap_or(false)>{*t}</option> }
                        }).collect_view()}
                    </select>
                </div>
                {move || show_variant.get().then(|| view! {
                    <div class="field" data-key=format!("{}[{i}].variant", k.key())>
                        <label>"Variant"</label>
                        <select aria-label="Variant" prop:disabled=move || c.read_only()
                            prop:value=move || step_variant.get()
                            on:change=move |ev| {
                                let v = event_target_value(&ev);
                                set(c, k, i, "variant", |a| a.variant = (!v.is_empty()).then_some(v));
                            }>
                            <option value="" prop:selected=move || step_variant.get().is_empty()>"— every computer —"</option>
                            {move || {
                                let mut names = variant_names.get();
                                // A name no variant has any more stays pickable, so it shows.
                                let cur = step_variant.get();
                                if !cur.is_empty() && !names.iter().any(|n| n.trim().eq_ignore_ascii_case(cur.trim())) {
                                    names.push(cur);
                                }
                                names.into_iter().map(|n| {
                                    let m = n.clone();
                                    let value = n.clone();
                                    view! { <option value=value prop:selected=move || step_variant.get().trim().eq_ignore_ascii_case(m.trim())>{n}</option> }
                                }).collect_view()
                            }}
                        </select>
                    </div>
                })}
                <div class="field wide">
                    <label>"Only when (PowerShell condition)"</label>
                    <input type="text" class="mono" aria-label="Condition" placeholder="Test-Path -LiteralPath 'C:\\Program Files\\App'"
                        prop:value=move || get(c, k, i, |a| a.condition.clone().unwrap_or_default()).unwrap_or_default()
                        prop:readOnly=move || c.read_only()
                        on:input=move |ev| { let v = event_target_value(&ev); set(c, k, i, "condition", |a| a.condition = (!v.trim().is_empty()).then_some(v)) } />
                </div>
            </div>
            <div class="toggles mt-10">
                <label class="toggle"><input type="checkbox" prop:checked=move || get(c, k, i, |a| a.enabled).unwrap_or(true)
                    prop:disabled=move || c.read_only()
                    on:change=move |ev| { let v = event_target_checked(&ev); set(c, k, i, "enabled", |a| a.enabled = v) } />
                    <span>"Enabled"<small>"A disabled step stays in the project but is not written."</small></span></label>
                <label class="toggle"><input type="checkbox" prop:checked=move || get(c, k, i, |a| a.continue_on_error).unwrap_or(false)
                    prop:disabled=move || c.read_only()
                    on:change=move |ev| { let v = event_target_checked(&ev); set(c, k, i, "continue_on_error", |a| a.continue_on_error = v) } />
                    <span>"Continue on error"<small>"Log the failure and carry on."</small></span></label>
                {move || can_hide.get().then(|| view! {
                    <label class="toggle"><input type="checkbox" prop:checked=move || get(c, k, i, |a| a.hides_arguments()).unwrap_or(false)
                        prop:disabled=move || c.read_only()
                        on:change=move |ev| {
                            let v = event_target_checked(&ev);
                            set(c, k, i, "params.SecureArgumentList", |a| {
                                if v {
                                    a.params.insert("SecureArgumentList".into(), ParamValue::Bool(true));
                                } else {
                                    a.params.retain(|key, _| !key.eq_ignore_ascii_case("SecureArgumentList"));
                                }
                            })
                        } />
                        <span>"Hide the arguments"<small>"For a licence key or password: SecureArgumentList keeps ArgumentList and AdditionalArgumentList out of the toolkit log, and adtwrap leaves them out of the documents. They are still in the script, and Windows Installer's own log of an MSI or MSP shows them in plain text."</small></span></label>
                })}
                <label class="toggle"><input type="checkbox" prop:checked=move || is_script.get()
                    prop:disabled=move || c.read_only()
                    on:change=move |ev| {
                        let v = event_target_checked(&ev);
                        set_fields(c, k, i, &["script", "command", "params"], |a| if v { a.script = Some(String::new()); a.command = None; a.params.clear(); } else { a.script = None; })
                    } />
                    <span>"Inline PowerShell"<small>"Write the step yourself instead of picking a command."</small></span></label>
            </div>
            {body}
            <div class="row-actions">
                <button class="btn small" type="button" prop:disabled=move || { c.read_only() || i == 0 } on:click=move |_| mv(i - 1)>"Move up"</button>
                <button class="btn small" type="button" prop:disabled=move || { c.read_only() || i + 1 >= len() } on:click=move |_| mv(i + 1)>"Move down"</button>
                <span class="spacer"></span>
                <button class="btn small" type="button" prop:disabled=move || c.read_only() on:click=move |_| {
                    sel.set(None);
                    c.remove(format!("{} step {} deleted", k.psadt(), i + 1), |p| { let l = p.actions_mut(k); if i < l.len() { l.remove(i); } });
                }>"Delete step"</button>
            </div>
        </section>
    }
}

fn value_text(v: &ParamValue) -> String {
    match v {
        ParamValue::Bool(b) => b.to_string(),
        ParamValue::Int(n) => n.to_string(),
        ParamValue::Float(f) => f.to_string(),
        ParamValue::String(s) => s.clone(),
        ParamValue::Array(a) => a.iter().map(value_text).collect::<Vec<_>>().join("\n"),
    }
}

fn parse_value(info: Option<&ParamInfo>, text: &str) -> ParamValue {
    let one = |t: &str| -> ParamValue {
        match info {
            Some(p) if p.is_integer() => t
                .trim()
                .parse()
                .map(ParamValue::Int)
                .unwrap_or_else(|_| t.into()),
            _ => t.into(),
        }
    };
    if info.is_some_and(|p| p.is_array) {
        ParamValue::Array(
            text.lines()
                .filter(|l| !l.trim().is_empty())
                .map(one)
                .collect(),
        )
    } else {
        one(text)
    }
}

fn params(c: Ctx, k: DeploymentKind, i: usize, command: String) -> impl IntoView {
    let command = StoredValue::new(command);
    let names =
        move || get(c, k, i, |a| a.params.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
    let available = move || {
        let have = names();
        let cmd = command.get_value();
        c.catalog.with(|cat| {
            cat.as_ref()
                .and_then(|cat| {
                    cat.commands
                        .iter()
                        .find(|x| x.name.eq_ignore_ascii_case(&cmd))
                })
                .map(|x| {
                    x.parameters
                        .iter()
                        .filter(|p| !have.iter().any(|h| h.eq_ignore_ascii_case(&p.name)))
                        .map(|p| p.name.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    };
    let row = move |name: String| {
        let info = param_info(c, &command.get_value(), &name);
        let n = StoredValue::new(name.clone());
        let at = format!("{}[{i}].params.{name}", k.key());
        let value = move || get(c, k, i, |a| a.params.get(&n.get_value()).cloned()).flatten();
        let write = move |v: ParamValue| {
            let name = n.get_value();
            set(c, k, i, &format!("params.{name}"), |a| {
                a.params.insert(name, v);
            })
        };
        let input = match &info {
            Some(p) if p.is_switch() || p.is_bool() => view! {
                <input type="checkbox" aria-label=name.clone() data-key=at
                    prop:checked=move || matches!(value(), Some(ParamValue::Bool(true)))
                    prop:disabled=move || c.read_only()
                    on:change=move |ev| write(ParamValue::Bool(event_target_checked(&ev))) />
            }
            .into_any(),
            Some(p) if p.validate_set.is_some() && !p.is_array => {
                let set_values = p.validate_set.clone().unwrap_or_default();
                view! {
                    <select aria-label=name.clone() data-key=at prop:disabled=move || c.read_only()
                        on:change=move |ev| write(ParamValue::String(event_target_value(&ev)))>
                        <option value="">"—"</option>
                        {set_values.into_iter().map(|v| {
                            let v2 = v.clone();
                            let v1 = v.clone(); view! { <option value=v1 selected=move || value().and_then(|x| x.as_str().map(str::to_string)) == Some(v2.clone())>{v}</option> }
                        }).collect_view()}
                    </select>
                }.into_any()
            }
            Some(p) if p.is_array => {
                let info = info.clone();
                view! {
                    <textarea class="mono" rows="2" aria-label=name.clone() data-key=at placeholder="one value per line" style="width:100%"
                        prop:value=move || value().map(|v| value_text(&v)).unwrap_or_default()
                        prop:readOnly=move || c.read_only()
                        on:input=move |ev| write(parse_value(info.as_ref(), &event_target_value(&ev)))></textarea>
                }.into_any()
            }
            _ => {
                let info = info.clone();
                view! {
                    <input type="text" class="mono" aria-label=name.clone() data-key=at
                        prop:value=move || value().map(|v| value_text(&v)).unwrap_or_default()
                        prop:readOnly=move || c.read_only()
                        on:input=move |ev| write(parse_value(info.as_ref(), &event_target_value(&ev))) />
                }.into_any()
            }
        };
        let help = info
            .as_ref()
            .and_then(|p| p.help.clone())
            .unwrap_or_default();
        view! {
            <span class="pn" title=help>{name.clone()}</span>
            {input}
            <button class="x" type="button" aria-label=format!("Remove {name}") title=format!("Remove {name}") prop:disabled=move || c.read_only()
                on:click=move |_| { let name = n.get_value(); set(c, k, i, &format!("params.{name}"), |a| { a.params.shift_remove(&name); }) }>"✕"</button>
        }
    };
    view! {
        <div class="params">
            <For each=names key=|n| n.clone() children=row />
        </div>
        <div class="row-actions">
            <select aria-label="Add parameter" prop:disabled=move || c.read_only()
                on:change=move |ev| {
                    let name = event_target_value(&ev);
                    if name.is_empty() { return; }
                    let info = param_info(c, &command.get_value(), &name);
                    let v = match &info {
                        Some(p) if p.is_switch() || p.is_bool() => ParamValue::Bool(true),
                        Some(p) if p.is_array => ParamValue::Array(Vec::new()),
                        _ => ParamValue::String(String::new()),
                    };
                    set(c, k, i, &format!("params.{name}"), |a| { a.params.insert(name, v); });
                }>
                <option value="" selected=true>"+ Parameter…"</option>
                {move || available().into_iter().map(|n| { let v = n.clone(); view! { <option value=v>{n}</option> } }).collect_view()}
            </select>
        </div>
    }
}

/// A switch of the installer framework the package's installer was built with.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
struct FrameworkOption {
    id: String,
    label: String,
    format: String,
    hint: String,
    replaces: bool,
}

/// The source record's framework, when step `i` runs the source record's installer
/// (`Start-ADTProcess` with that file as its FilePath).
fn installer_framework(c: Ctx, k: DeploymentKind, i: usize) -> Option<String> {
    let (file, framework) = c.project.with(|p| {
        let s = p.as_ref()?.source.as_ref()?;
        Some((s.file.clone(), s.framework.clone()?))
    })?;
    let file = file_name(&file).to_ascii_lowercase();
    get(c, k, i, |a| {
        a.command
            .as_deref()
            .is_some_and(|cmd| cmd.eq_ignore_ascii_case("Start-ADTProcess"))
            && a.params.iter().any(|(n, v)| {
                n.eq_ignore_ascii_case("FilePath")
                    && v.as_str().is_some_and(|f| {
                        !file.is_empty() && file_name(f).eq_ignore_ascii_case(&file)
                    })
            })
    })
    .unwrap_or(false)
    .then_some(framework)
}

fn file_name(path: &str) -> &str {
    let path = path.trim().trim_matches(|ch| ch == '"' || ch == '\'');
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// The value of `option` in `args`, read after its switch: the quoted text, or the word
/// (NSIS `/D=` takes the rest of the line).
fn option_value(args: &str, format: &str) -> String {
    let prefix = format.split("{}").next().unwrap_or(format);
    let quoted = prefix.ends_with('"');
    let prefix = prefix.trim_end_matches('"').to_ascii_lowercase();
    if prefix.is_empty() {
        return String::new();
    }
    let lower = args.to_ascii_lowercase();
    let Some(at) = lower.find(&prefix) else {
        return String::new();
    };
    let rest = &args[at + prefix.len()..];
    if let Some(inner) = rest.strip_prefix('"') {
        inner.split('"').next().unwrap_or_default().to_string()
    } else if quoted || prefix.eq_ignore_ascii_case("/d=") {
        rest.trim().to_string()
    } else {
        rest.split_whitespace()
            .next()
            .unwrap_or_default()
            .to_string()
    }
}

/// The switches of the installer's framework, written into the step's ArgumentList.
fn installer_options(c: Ctx, k: DeploymentKind, i: usize) -> impl IntoView {
    let framework = Memo::new(move |_| installer_framework(c, k, i));
    let options = RwSignal::new(Vec::<FrameworkOption>::new());
    Effect::new(move |_| {
        let Some(name) = framework.get() else {
            options.set(Vec::new());
            return;
        };
        spawn_local(async move {
            match api::call::<Vec<FrameworkOption>>(
                "framework_options",
                json!({ "framework": name }),
            )
            .await
            {
                Ok(list) => {
                    options.try_set(list);
                }
                Err(e) => c.say(e),
            }
        });
    });
    let args = move || {
        get(c, k, i, |a| {
            a.params
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case("ArgumentList"))
                .map(|(_, v)| value_text(v))
        })
        .flatten()
        .unwrap_or_default()
    };
    let apply = move |option: String, value: String| {
        let Some(name) = framework.get_untracked() else {
            return;
        };
        let current = args();
        spawn_local(async move {
            match api::call::<String>(
                "framework_args",
                json!({ "framework": name, "option": option, "args": current, "value": value }),
            )
            .await
            {
                Ok(new) if new != current => {
                    set(c, k, i, "params.ArgumentList", |a| {
                        let key = a
                            .params
                            .keys()
                            .find(|n| n.eq_ignore_ascii_case("ArgumentList"))
                            .cloned()
                            .unwrap_or_else(|| "ArgumentList".to_string());
                        if new.is_empty() {
                            a.params.shift_remove(&key);
                        } else {
                            a.params.insert(key, ParamValue::String(new));
                        }
                    });
                }
                Ok(_) => {}
                Err(e) => c.say(e),
            }
        });
    };
    let row = move |o: FrameworkOption| {
        let FrameworkOption {
            id,
            label,
            format,
            hint,
            replaces,
        } = o;
        let at = format!("{}[{i}].framework.{id}", k.key());
        let aria = label.clone();
        view! {
            <div class="field wide">
                <label for=at.clone()>{label}
                    {replaces.then(|| view! { <span class="badge">"replaces all switches"</span> })}
                </label>
                <input type="text" class="mono" id=at aria-label=aria
                    prop:value=move || option_value(&args(), &format)
                    prop:readOnly=move || c.read_only()
                    on:change=move |ev| apply(id.clone(), event_target_value(&ev)) />
                <span class="inherit">{hint}</span>
            </div>
        }
    };
    // What the setup can do in Windows Sandbox: unpack the MSI it carries, record an
    // answer file. Asked once per framework.
    let tools = RwSignal::new((false, false));
    Effect::new(move |_| {
        let Some(name) = framework.get() else {
            tools.set((false, false));
            return;
        };
        spawn_local(async move {
            if let Ok(t) =
                api::call::<serde_json::Value>("framework_tools", json!({ "framework": name }))
                    .await
            {
                let flag = |k: &str| {
                    t.get(k)
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false)
                };
                tools.try_set((flag("extract"), flag("record")));
            }
        });
    });
    let run_tool = move |which: &'static str| {
        let Some(dir) = c.project_dir() else { return };
        if c.test_running.get_untracked() {
            c.say("A sandbox run is under way; wait for it, or cancel it on the Test step");
            return;
        }
        c.test_running.set(true);
        c.test_log.set(Vec::new());
        c.test_error.set(None);
        c.note(match which {
            "record" => "Recording an answer file in Windows Sandbox: go through the setup in the sandbox window".to_string(),
            _ => "Unpacking the setup in Windows Sandbox; the Test step shows its progress".to_string(),
        });
        spawn_local(async move {
            let r = api::call::<serde_json::Value>(
                "sandbox_tool",
                json!({ "project_dir": dir.clone(), "which": which }),
            )
            .await;
            c.test_running.set(false);
            match r {
                Ok(o) => {
                    let note = o
                        .get("note")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("Done");
                    c.note(note.to_string());
                    // The new files are in the package now.
                    if c.project_dir().as_deref() == Some(dir.as_str()) {
                        c.reload();
                    }
                }
                Err(e) => c.fail(e),
            }
        });
    };
    let busy = move || c.test_running.get() || c.read_only();
    move || {
        let name = framework.get()?;
        let list = options.get();
        let (extract, record) = tools.get();
        (!list.is_empty() || extract || record).then(|| {
            view! {
                <div class="field-label mt-10">{format!("{name} options")}</div>
                <div class="grid mt-10">
                    {list.into_iter().map(row).collect_view()}
                </div>
                {(extract || record).then(|| view! {
                    <div class="row-actions mt-10">
                        {extract.then(|| view! {
                            <button class="btn small" type="button" prop:disabled=busy
                                title="Runs the setup in Windows Sandbox to unpack the MSI it carries into Files; nothing is installed"
                                on:click=move |_| run_tool("extract")>"Unpack in Windows Sandbox"</button>
                        })}
                        {record.then(|| view! {
                            <button class="btn small" type="button" prop:disabled=busy
                                title="Opens the setup on the sandbox desktop; go through it, and setup.iss comes back into Files beside the setup"
                                on:click=move |_| run_tool("record")>"Record setup.iss in Windows Sandbox"</button>
                        })}
                    </div>
                })}
            }
        })
    }
}

/// `NAME=value` and `"quoted text"` stay one token; spaces split the rest.
fn msi_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for ch in text.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                cur.push(ch);
            }
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The property a token sets, upper-cased: `ALLUSERS=1` → `ALLUSERS`. Switches set none.
fn token_property(token: &str) -> Option<String> {
    let (name, _) = token.split_once('=')?;
    (!name.is_empty() && !name.starts_with(['/', '-'])).then(|| name.to_ascii_uppercase())
}

/// The value `list` gives property `name`, without quotes; the last one wins.
fn property_value(list: &[String], name: &str) -> Option<String> {
    list.iter()
        .flat_map(|l| msi_tokens(l))
        .rev()
        .find(|t| token_property(t).as_deref() == Some(name))
        .map(|t| {
            let v = t.split_once('=').map(|(_, v)| v).unwrap_or_default();
            v.trim_matches('"').to_string()
        })
}

/// `list` with property `name` set to `value`, or taken out when `value` is empty.
/// Everything else in the list stays as it was written.
fn with_property(list: &[String], name: &str, value: &str) -> Vec<String> {
    let mut out: Vec<String> = list
        .iter()
        .map(|l| {
            let tokens = msi_tokens(l);
            if tokens
                .iter()
                .any(|t| token_property(t).as_deref() == Some(name))
            {
                tokens
                    .into_iter()
                    .filter(|t| token_property(t).as_deref() != Some(name))
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                l.clone()
            }
        })
        .filter(|l| !l.trim().is_empty())
        .collect();
    let value = value.trim();
    if !value.is_empty() {
        out.push(if value.contains(char::is_whitespace) {
            format!("{name}=\"{value}\"")
        } else {
            format!("{name}={value}")
        });
    }
    out
}

/// A parameter's value as a list of strings.
fn string_list(v: Option<&ParamValue>) -> Vec<String> {
    match v {
        Some(ParamValue::String(s)) if !s.trim().is_empty() => vec![s.clone()],
        Some(ParamValue::Array(items)) => items
            .iter()
            .filter_map(ParamValue::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// The options of an MSI install step: the MSI's own properties, transforms in the order
/// they apply, patches and the log file name.
fn msi_options(c: Ctx, k: DeploymentKind, i: usize) -> impl IntoView {
    let param = move |name: &'static str| {
        get(c, k, i, |a| {
            a.params
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.clone())
        })
        .flatten()
    };
    // Memos, so that an edit elsewhere in the project does not rebuild the panel and its
    // inputs (which would drop the focus).
    let is_install = Memo::new(move |_| {
        get(c, k, i, |a| {
            a.command
                .as_deref()
                .is_some_and(|cmd| cmd.eq_ignore_ascii_case("Start-ADTMsiProcess"))
        })
        .unwrap_or(false)
            && param("Action")
                .as_ref()
                .and_then(ParamValue::as_str)
                .is_none_or(|v| v.eq_ignore_ascii_case("Install"))
    });
    // Writes a list parameter under its existing spelling; an empty list removes it.
    let put = move |name: &'static str, list: Vec<String>| {
        set(c, k, i, &format!("params.{name}"), |a| {
            let key = a
                .params
                .keys()
                .find(|n| n.eq_ignore_ascii_case(name))
                .cloned()
                .unwrap_or_else(|| name.to_string());
            if list.is_empty() {
                a.params.shift_remove(&key);
            } else {
                a.params.insert(
                    key,
                    ParamValue::Array(list.into_iter().map(ParamValue::String).collect()),
                );
            }
        });
    };
    let package_files = move |ext: &'static str| {
        c.open.with(|o| {
            o.as_ref()
                .map(|o| {
                    o.files
                        .iter()
                        .filter(|f| f.to_ascii_lowercase().ends_with(ext))
                        .filter(|f| !f.contains(['\\', '/']))
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    };
    // The MSI's own public properties, when the step installs the source MSI.
    let properties = Memo::new(move |_| {
        let file = param("FilePath")
            .as_ref()
            .and_then(ParamValue::as_str)
            .map(|f| file_name(f).to_ascii_lowercase())
            .unwrap_or_default();
        c.project.with(|p| {
            p.as_ref()
                .and_then(|p| p.source.as_ref())
                .filter(|s| !file.is_empty() && file_name(&s.file).eq_ignore_ascii_case(&file))
                .map(|s| s.properties.clone())
                .unwrap_or_default()
        })
    });
    let transforms_view = move || {
        let chosen = string_list(param("Transforms").as_ref());
        let available: Vec<String> = package_files(".mst")
            .into_iter()
            .filter(|f| !chosen.iter().any(|c| c.eq_ignore_ascii_case(f)))
            .collect();
        if chosen.is_empty() && available.is_empty() {
            return view! { <p class="note">"No .mst files in Files."</p> }.into_any();
        }
        let n = chosen.len();
        let rows = chosen
            .clone()
            .into_iter()
            .enumerate()
            .map(|(at, name)| {
                let (up, down, out) = (chosen.clone(), chosen.clone(), chosen.clone());
                view! {
                    <li>
                        <span class="mono">{format!("{}. {name}", at + 1)}</span>" "
                        <button class="btn small" type="button" title=format!("Apply {name} earlier") aria-label=format!("Apply {name} earlier")
                            prop:disabled=move || c.read_only() || at == 0
                            on:click=move |_| { let mut l = up.clone(); l.swap(at, at - 1); put("Transforms", l) }>"↑"</button>
                        <button class="btn small" type="button" title=format!("Apply {name} later") aria-label=format!("Apply {name} later")
                            prop:disabled=move || c.read_only() || at + 1 == n
                            on:click=move |_| { let mut l = down.clone(); l.swap(at, at + 1); put("Transforms", l) }>"↓"</button>
                        <button class="btn small" type="button" title=format!("Do not apply {name}") aria-label=format!("Remove {name}")
                            prop:disabled=move || c.read_only()
                            on:click=move |_| { let mut l = out.clone(); l.remove(at); put("Transforms", l) }>"Remove"</button>
                    </li>
                }
            })
            .collect_view();
        let adds = available
            .into_iter()
            .map(|name| {
                let chosen = chosen.clone();
                let label = format!("+ {name}");
                view! {
                    <button class="btn small" type="button" prop:disabled=move || c.read_only()
                        on:click=move |_| { let mut l = chosen.clone(); l.push(name.clone()); put("Transforms", l) }>{label}</button>
                }
            })
            .collect_view();
        view! {
            <ul style="margin:0;padding-left:18px">{rows}</ul>
            <div class="row-actions">{adds}</div>
        }
        .into_any()
    };
    let patches_view = move || {
        let chosen = string_list(param("Patches").as_ref());
        let files = package_files(".msp");
        if files.is_empty() && chosen.is_empty() {
            return view! { <p class="note">"No .msp files in Files."</p> }.into_any();
        }
        files
            .into_iter()
            .map(|name| {
                let on = chosen.iter().any(|c| c.eq_ignore_ascii_case(&name));
                let chosen = chosen.clone();
                let shown = name.clone();
                view! {
                    <label class="toggle">
                        <input type="checkbox" prop:checked=on prop:disabled=move || c.read_only()
                            on:change=move |ev| {
                                let mut l: Vec<String> = chosen.iter().filter(|c| !c.eq_ignore_ascii_case(&name)).cloned().collect();
                                if event_target_checked(&ev) { l.push(name.clone()); }
                                put("Patches", l)
                            } />
                        <span class="mono">{shown}</span>
                    </label>
                }
            })
            .collect_view()
            .into_any()
    };
    let properties_view = move || {
        let props = properties.get();
        if props.is_empty() {
            return None;
        }
        let rows = props
            .into_iter()
            .map(|(name, default)| {
                let id = format!("{}[{i}].property.{name}", k.key());
                let aria = name.clone();
                let read = name.clone();
                view! {
                    <tr>
                        <td class="mono"><label for=id.clone()>{name.clone()}</label></td>
                        <td class="mono">{default.clone()}</td>
                        <td><input type="text" class="mono" id=id aria-label=aria placeholder=default
                            prop:value=move || property_value(&string_list(param("AdditionalArgumentList").as_ref()), &read).unwrap_or_default()
                            prop:readOnly=move || c.read_only()
                            on:change=move |ev| {
                                let list = string_list(param("AdditionalArgumentList").as_ref());
                                put("AdditionalArgumentList", with_property(&list, &name, &event_target_value(&ev)))
                            } /></td>
                    </tr>
                }
            })
            .collect_view();
        Some(view! {
            <div class="field-label mt-10">"Properties"</div>
            <p class="note">"The public properties in the MSI's Property table. A value here goes into the step's AdditionalArgumentList; an empty one leaves the MSI's own."</p>
            <div class="tablewrap"><table class="list">
                <thead><tr><th>"Property"</th><th>"In the MSI"</th><th>"Set to"</th></tr></thead>
                <tbody>{rows}</tbody>
            </table></div>
        })
    };
    let log_id = format!("{}[{i}].msi.LogFileName", k.key());
    move || {
        is_install.get().then(|| {
            let log_id = log_id.clone();
            view! {
                <div class="field-label mt-10">"MSI options"</div>
                {properties_view}
                <div class="field-label mt-10">"Transforms, in the order they apply"</div>
                {transforms_view}
                <div class="field-label mt-10">"Patches"</div>
                {patches_view}
                <div class="grid mt-10">
                    <div class="field wide">
                        <label for=log_id.clone()>"Log file name"</label>
                        <input type="text" class="mono" id=log_id aria-label="Log file name"
                            prop:value=move || param("LogFileName").as_ref().and_then(ParamValue::as_str).map(str::to_string).unwrap_or_default()
                            prop:readOnly=move || c.read_only()
                            on:change=move |ev| {
                                let v = event_target_value(&ev);
                                set(c, k, i, "params.LogFileName", |a| {
                                    let key = a.params.keys().find(|n| n.eq_ignore_ascii_case("LogFileName")).cloned().unwrap_or_else(|| "LogFileName".into());
                                    if v.trim().is_empty() { a.params.shift_remove(&key); } else { a.params.insert(key, ParamValue::String(v.trim().to_string())); }
                                })
                            } />
                        <span class="inherit">"Empty: PSADT names the log after the MSI, in its MSI log folder."</span>
                    </div>
                </div>
            }
        })
    }
}

fn ord(p: Phase) -> u8 {
    match p {
        Phase::Pre => 0,
        Phase::Main => 1,
        Phase::Post => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msi_properties_in_an_argument_list() {
        let list = vec![
            r#"ALLUSERS=1 INSTALLDIR="C:\Program Files\App" /qn"#.to_string(),
            "SERVER=old".to_string(),
        ];
        assert_eq!(
            property_value(&list, "INSTALLDIR").as_deref(),
            Some(r"C:\Program Files\App")
        );
        assert_eq!(property_value(&list, "SERVER").as_deref(), Some("old"));
        assert_eq!(property_value(&list, "MISSING"), None);
        assert_eq!(
            with_property(&list, "SERVER", "new one"),
            [
                r#"ALLUSERS=1 INSTALLDIR="C:\Program Files\App" /qn"#,
                r#"SERVER="new one""#
            ]
        );
        assert_eq!(
            with_property(&list, "ALLUSERS", ""),
            [r#"INSTALLDIR="C:\Program Files\App" /qn"#, "SERVER=old"]
        );
        assert_eq!(
            with_property(&["SERVER=x".into()], "SERVER", ""),
            Vec::<String>::new()
        );
    }

    #[test]
    fn an_option_value_is_read_after_its_switch() {
        let a = r#"/VERYSILENT /DIR="C:\Program Files\App" /MERGETASKS="!desktopicon""#;
        assert_eq!(option_value(a, r#"/DIR="{}""#), r"C:\Program Files\App");
        assert_eq!(option_value(a, r#"/MERGETASKS="{}""#), "!desktopicon");
        assert_eq!(option_value(a, r#"/LOG="{}""#), "");
        assert_eq!(option_value("/S /D=C:\\My App", "/D={}"), "C:\\My App");
        assert_eq!(
            option_value(r#"/s /f1"C:\a.iss""#, r#"/s /f1"{}""#),
            r"C:\a.iss"
        );
        assert_eq!(file_name(r"$adtSession.DirFiles\setup.exe"), "setup.exe");
    }

    #[test]
    fn a_location_selects_its_step() {
        assert_eq!(
            target("uninstall[2].params.Path"),
            Some((DeploymentKind::Uninstall, Some(2)))
        );
        assert_eq!(target("install"), Some((DeploymentKind::Install, None)));
        assert_eq!(target("install[x]"), None);
        assert_eq!(target("detection[0]"), None);
    }
}
