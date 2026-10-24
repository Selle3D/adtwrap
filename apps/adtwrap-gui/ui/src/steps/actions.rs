//! 3 Actions: the steps of Install, Uninstall and Repair, in Pre, Main and Post lanes.

use adtwrap_types::{Action, DeploymentKind, InstallAs, ParamInfo, ParamValue, Phase};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::{diagnostics, head, per_user};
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

pub fn view() -> impl IntoView {
    let c = ctx();
    let kind = RwSignal::new(DeploymentKind::Install);
    let sel = RwSignal::new(None::<usize>);
    Effect::new(move |_| {
        let id = sel.get().map(|i| format!("{}[{i}]", kind.get().key()));
        c.span.set(id);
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
                    on:click=move |_| { kind.set(k); sel.set(None); }>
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
                    <div class="card" aria-current=move || (sel.get() == Some(i)).to_string() on:click=move |_| sel.set(Some(i))>
                        <div class="row">
                            <span class="cmd">{label}</span>
                            {(!a.enabled).then(|| view! { <span class="badge">"disabled"</span> })}
                            {a.condition.is_some().then(|| view! { <span class="badge kind">"if"</span> })}
                            {a.continue_on_error.then(|| view! { <span class="badge">"continue on error"</span> })}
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
        view! {
            <div class="lane">
                <header><b>{title}</b><span class="spacer"></span>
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
        if let Ok(i) = v.parse::<usize>()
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
    let import_reg = move |_| {
        spawn_local(async move {
            let Ok(Some(path)) =
                api::call::<Option<String>>("pick_file", json!({ "kind": "reg" })).await
            else {
                return;
            };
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
                Ok(r) if r.per_user.is_empty() => insert_reg(&name, r.script),
                Ok(r) => {
                    reg_choice.try_set(Some((path, name, r)));
                }
                Err(e) => c.say(e),
            }
        });
    };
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
                Ok(r) => insert_reg(&name, r.script),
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
                {groups}
            </select>
            <button class="btn" type="button" prop:disabled=move || c.read_only() on:click=import_reg>"Import .reg…"</button>
        </div>
        {reg_question}
        <datalist id="adt-commands">
            {move || c.catalog.with(|cat| cat.as_ref().map(|cat| cat.commands.iter().map(|k| {
                view! { <option value=k.name.clone()>{k.synopsis.clone()}</option> }
            }).collect_view()))}
        </datalist>
        <div class="lanes">
            {LANES.iter().map(|(ph, t)| lane(*ph, t)).collect_view()}
        </div>
        {editor}
    }
}

fn action_editor(
    c: Ctx,
    k: DeploymentKind,
    i: usize,
    sel: RwSignal<Option<usize>>,
) -> impl IntoView {
    let is_script = Memo::new(move |_| get(c, k, i, |a| a.script.is_some()).unwrap_or(false));
    let command = Memo::new(move |_| {
        get(c, k, i, |a| a.command.clone().unwrap_or_default()).unwrap_or_default()
    });
    let len = move || {
        c.project
            .with(|p| p.as_ref().map_or(0, |p| p.actions(k).len()))
    };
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
                <div class="field wide" style="margin-top:10px">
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
                <div class="grid" style="margin-top:10px">
                    <div class="field wide">
                        <label>"Command"</label>
                        <input type="text" class="mono" list="adt-commands" aria-label="Command" placeholder="Start-ADTMsiProcess"
                            prop:value=move || command.get()
                            prop:readOnly=move || c.read_only()
                            on:input=move |ev| { let v = event_target_value(&ev); set(c, k, i, "command", |a| a.command = (!v.trim().is_empty()).then_some(v)) } />
                        <span class="inherit">{synopsis}</span>
                    </div>
                </div>
                {move || params(c, k, i, command.get())}
            }
            .into_any()
        }
    };

    view! {
        <section class="group" style="margin-top:14px">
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
                <div class="field wide">
                    <label>"Only when (PowerShell condition)"</label>
                    <input type="text" class="mono" aria-label="Condition" placeholder="Test-Path -LiteralPath 'C:\\Program Files\\App'"
                        prop:value=move || get(c, k, i, |a| a.condition.clone().unwrap_or_default()).unwrap_or_default()
                        prop:readOnly=move || c.read_only()
                        on:input=move |ev| { let v = event_target_value(&ev); set(c, k, i, "condition", |a| a.condition = (!v.trim().is_empty()).then_some(v)) } />
                </div>
            </div>
            <div class="toggles" style="margin-top:10px">
                <label class="toggle"><input type="checkbox" prop:checked=move || get(c, k, i, |a| a.enabled).unwrap_or(true)
                    prop:disabled=move || c.read_only()
                    on:change=move |ev| { let v = event_target_checked(&ev); set(c, k, i, "enabled", |a| a.enabled = v) } />
                    <span>"Enabled"<small>"A disabled step stays in the project but is not written."</small></span></label>
                <label class="toggle"><input type="checkbox" prop:checked=move || get(c, k, i, |a| a.continue_on_error).unwrap_or(false)
                    prop:disabled=move || c.read_only()
                    on:change=move |ev| { let v = event_target_checked(&ev); set(c, k, i, "continue_on_error", |a| a.continue_on_error = v) } />
                    <span>"Continue on error"<small>"Log the failure and carry on."</small></span></label>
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
                    c.edit(|p| { let l = p.actions_mut(k); if i < l.len() { l.remove(i); } });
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
        let value = move || get(c, k, i, |a| a.params.get(&n.get_value()).cloned()).flatten();
        let write = move |v: ParamValue| {
            let name = n.get_value();
            set(c, k, i, &format!("params.{name}"), |a| {
                a.params.insert(name, v);
            })
        };
        let input = match &info {
            Some(p) if p.is_switch() || p.is_bool() => view! {
                <input type="checkbox" aria-label=name.clone()
                    prop:checked=move || matches!(value(), Some(ParamValue::Bool(true)))
                    prop:disabled=move || c.read_only()
                    on:change=move |ev| write(ParamValue::Bool(event_target_checked(&ev))) />
            }
            .into_any(),
            Some(p) if p.validate_set.is_some() && !p.is_array => {
                let set_values = p.validate_set.clone().unwrap_or_default();
                view! {
                    <select aria-label=name.clone() prop:disabled=move || c.read_only()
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
                    <textarea class="mono" rows="2" aria-label=name.clone() placeholder="one value per line" style="width:100%"
                        prop:value=move || value().map(|v| value_text(&v)).unwrap_or_default()
                        prop:readOnly=move || c.read_only()
                        on:input=move |ev| write(parse_value(info.as_ref(), &event_target_value(&ev)))></textarea>
                }.into_any()
            }
            _ => {
                let info = info.clone();
                view! {
                    <input type="text" class="mono" aria-label=name.clone()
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
            <button class="x" type="button" aria-label=format!("Remove {name}") prop:disabled=move || c.read_only()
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

fn ord(p: Phase) -> u8 {
    match p {
        Phase::Pre => 0,
        Phase::Main => 1,
        Phase::Post => 2,
    }
}
