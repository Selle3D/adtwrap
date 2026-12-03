//! Intune delivery: the run time, restart, requirements, dependencies and detection Intune
//! gets with the app. The package edits it on the Publish step, a template in Settings ›
//! Templates; both share the two lists here. Nothing here assigns the app to anyone: that
//! is done in the Intune admin center.

use adtwrap_types::{IntuneDelivery, IntuneDependency, IntuneRestart, RequirementScript};
use leptos::prelude::*;

use crate::editor::CodeEditor;
use crate::state::ctx;
use crate::widgets::{number_opt, select, tag, toggle, untag};

/// The restart choices, in the admin center's words.
pub const RESTART: &[(&str, &str)] = &[
    (
        "based-on-return-code",
        "Determine behavior based on return codes",
    ),
    ("allow", "App install may force a device restart"),
    ("suppress", "No specific action"),
    ("force", "Intune will force a mandatory device restart"),
];

const REQUIREMENT_HINT: &str = "The device may have the app when the script writes True.";
const DEPENDENCY_HINT: &str =
    "A package is taken in its newest version published to Intune from adtwrap; publish it first.";
pub const NATIVE_HINT: &str = "Sent as Intune's MSI, file and registry rules, readable in the admin center. A script rule, an HKCU rule, a file date or variants with rules of their own keep the detection script.";

/// A change to the delivery settings.
pub type Edit = Box<dyn FnOnce(&mut IntuneDelivery) + Send + Sync>;

/// Where the lists read and write: the open package or a template.
#[derive(Clone, Copy)]
pub struct Bind {
    pub get: Signal<IntuneDelivery>,
    /// The field's key (`intune.dependencies[0]`) and the change.
    pub set: Callback<(String, Edit)>,
    pub read_only: Signal<bool>,
    /// Each keystroke is a change (the package, with Undo); otherwise a field changes when
    /// it is left (a template, saved to the company folder).
    pub live: bool,
}

impl Bind {
    fn edit(self, key: String, f: impl FnOnce(&mut IntuneDelivery) + Send + Sync + 'static) {
        self.set.run((key, Box::new(f)));
    }

    /// Removes item `i` of a list. A template is saved at once, outside the package's
    /// Undo: the toast's Undo puts the item back where it was.
    fn remove<T: Clone + Send + Sync + 'static>(
        self,
        key: String,
        what: &'static str,
        list: fn(&mut IntuneDelivery) -> &mut Vec<T>,
        i: usize,
    ) {
        let mut copy = self.get.get_untracked();
        let Some(item) = list(&mut copy).get(i).cloned() else {
            return;
        };
        self.edit(key.clone(), move |d| {
            let l = list(d);
            if i < l.len() {
                l.remove(i);
            }
        });
        if !self.live {
            crate::state::ctx().say_undo_with(
                format!("{what} removed from the template"),
                move || {
                    let item = item.clone();
                    self.edit(key.clone(), move |d| {
                        let l = list(d);
                        l.insert(i.min(l.len()), item);
                    });
                },
            );
        }
    }

    fn script<T: Default>(self, i: usize, f: impl FnOnce(&RequirementScript) -> T) -> T {
        self.get
            .with(|d| d.requirement_scripts.get(i).map(f).unwrap_or_default())
    }

    fn dep<T: Default>(self, i: usize, f: impl FnOnce(&IntuneDependency) -> T) -> T {
        self.get
            .with(|d| d.dependencies.get(i).map(f).unwrap_or_default())
    }
}

/// A new dependency: a package, installed automatically.
fn new_dependency() -> IntuneDependency {
    IntuneDependency {
        package: Some(String::new()),
        app_id: None,
        auto_install: true,
    }
}

/// The requirement scripts and the dependencies. `list_id` names the datalist of package
/// suggestions (`Vendor\App`).
/// `deps`: the dependencies too (a template); the package keeps them in the shared card.
pub fn lists(
    b: Bind,
    suggestions: Signal<Vec<String>>,
    list_id: &'static str,
    deps_too: bool,
) -> impl IntoView {
    let scripts = move || b.get.with(|d| d.requirement_scripts.len());
    let deps = move || b.get.with(|d| d.dependencies.len());
    let script_row = move |i: usize| {
        let name_key = format!("intune.requirement_scripts[{i}].name");
        let script_key = format!("intune.requirement_scripts[{i}].script");
        let k1 = name_key.clone();
        let k2 = name_key.clone();
        let k3 = script_key.clone();
        let k4 = format!("intune.requirement_scripts[{i}].run_as_32bit");
        let set_name = move |v: String| {
            b.edit(k1.clone(), move |d| {
                if let Some(r) = d.requirement_scripts.get_mut(i) {
                    r.name = v;
                }
            })
        };
        let set_name2 = set_name.clone();
        let set_script = move |v: String| {
            b.edit(k3.clone(), move |d| {
                if let Some(r) = d.requirement_scripts.get_mut(i) {
                    r.script = v;
                }
            })
        };
        let script_value = Signal::derive(move || b.script(i, |r| r.script.clone()));
        let script_field = if b.live {
            view! { <CodeEditor value=script_value read_only=b.read_only on_change=set_script height="140px" /> }.into_any()
        } else {
            let set_script = set_script.clone();
            view! {
                <textarea class="mono" aria-label="Script" prop:value=move || script_value.get()
                    prop:readOnly=move || b.read_only.get()
                    on:change=move |ev| set_script(event_target_value(&ev))></textarea>
            }
            .into_any()
        };
        view! {
            <div class="delivery-item" data-key=format!("intune.requirement_scripts[{i}]")>
                <div class="item-head">
                    <b>{format!("Requirement {}", i + 1)}</b><span class="spacer"></span>
                    <button aria-label=format!("Remove requirement script {}", i + 1) class="btn small" type="button" prop:disabled=move || b.read_only.get()
                        on:click=move |_| b.remove(format!("intune.requirement_scripts[{i}]"), "Requirement script", |d| &mut d.requirement_scripts, i)>"Remove"</button>
                </div>
                <div class="grid">
                    <div class="field" data-key=k2>
                        <label>"Name"</label>
                        <input type="text" aria-label=format!("Requirement {} name", i + 1)
                            prop:value=move || b.script(i, |r| r.name.clone())
                            prop:readOnly=move || b.read_only.get()
                            on:input=move |ev| if b.live { set_name(event_target_value(&ev)) }
                            on:change=move |ev| if !b.live { set_name2(event_target_value(&ev)) } />
                    </div>
                    <label class="toggle">
                        <input type="checkbox" prop:checked=move || b.script(i, |r| r.run_as_32bit)
                            prop:disabled=move || b.read_only.get()
                            on:change=move |ev| {
                                let v = event_target_checked(&ev);
                                b.edit(k4.clone(), move |d| if let Some(r) = d.requirement_scripts.get_mut(i) { r.run_as_32bit = v });
                            } />
                        <span>"Run as 32-bit"<small>"In 32-bit PowerShell on a 64-bit device."</small></span>
                    </label>
                </div>
                <div class="field wide mt-10" data-key=script_key>
                    <label>"PowerShell: write True when the device may have the app"</label>
                    {script_field}
                </div>
            </div>
        }
    };
    let dep_row = move |i: usize| {
        let key = format!("intune.dependencies[{i}]");
        let is_id = move || b.dep(i, |d| d.app_id.is_some());
        let k1 = key.clone();
        let k2 = key.clone();
        let k3 = format!("intune.dependencies[{i}].auto_install");
        let set_kind = move |v: String| {
            b.edit(k1.clone(), move |d| {
                if let Some(x) = d.dependencies.get_mut(i) {
                    if v == "id" {
                        x.app_id = Some(x.app_id.take().unwrap_or_default());
                        x.package = None;
                    } else {
                        x.package = Some(x.package.take().unwrap_or_default());
                        x.app_id = None;
                    }
                }
            })
        };
        let set_text = move |v: String| {
            b.edit(k2.clone(), move |d| {
                if let Some(x) = d.dependencies.get_mut(i) {
                    if x.app_id.is_some() {
                        x.app_id = Some(v);
                    } else {
                        x.package = Some(v);
                    }
                }
            })
        };
        let set_text2 = set_text.clone();
        view! {
            <div class="delivery-item">
                <div class="item-head">
                    <b>{format!("Dependency {}", i + 1)}</b><span class="spacer"></span>
                    <button aria-label=format!("Remove dependency {}", i + 1) class="btn small" type="button" prop:disabled=move || b.read_only.get()
                        on:click=move |_| b.remove(format!("intune.dependencies[{i}]"), "Dependency", |d| &mut d.dependencies, i)>"Remove"</button>
                </div>
                <div class="grid">
                    <div class="field">
                        <label>"Depends on"</label>
                        <select aria-label=format!("Dependency {} kind", i + 1) prop:disabled=move || b.read_only.get()
                            on:change=move |ev| set_kind(event_target_value(&ev))>
                            <option value="package" selected=move || !is_id()>"A package"</option>
                            <option value="id" selected=is_id>"An Intune app id"</option>
                        </select>
                    </div>
                    <div class="field" data-key=key>
                        <label>{move || if is_id() { "Intune app id" } else { "Package (Vendor\\App)" }}</label>
                        <input type="text" class="mono"
                            aria-label=move || if is_id() { format!("Dependency {} Intune app id", i + 1) } else { format!("Dependency {} package", i + 1) }
                            list=move || (!is_id()).then_some(list_id)
                            placeholder=move || if is_id() { "00000000-0000-0000-0000-000000000000" } else { "Vendor\\App" }
                            prop:value=move || b.dep(i, |d| d.app_id.clone().or_else(|| d.package.clone()).unwrap_or_default())
                            prop:readOnly=move || b.read_only.get()
                            on:input=move |ev| if b.live { set_text(event_target_value(&ev)) }
                            on:change=move |ev| if !b.live { set_text2(event_target_value(&ev)) } />
                    </div>
                    <label class="toggle">
                        <input type="checkbox" prop:checked=move || b.dep(i, |d| d.auto_install)
                            prop:disabled=move || b.read_only.get()
                            on:change=move |ev| {
                                let v = event_target_checked(&ev);
                                b.edit(k3.clone(), move |d| if let Some(x) = d.dependencies.get_mut(i) { x.auto_install = v });
                            } />
                        <span>"Install it automatically"<small>"Off: the app waits until it is there."</small></span>
                    </label>
                </div>
            </div>
        }
    };
    view! {
        <div>
            <h4 class="delivery-sub">"Requirement scripts"</h4>
            <p class="note gap-below">{REQUIREMENT_HINT}</p>
            <For each=move || 0..scripts() key=|i| *i children=script_row />
            <div class="row-actions">
                <button class="btn small" type="button" prop:disabled=move || b.read_only.get()
                    on:click=move |_| b.edit("intune.requirement_scripts".into(), |d| d.requirement_scripts.push(RequirementScript::default()))>"+ Requirement script"</button>
            </div>
            <Show when=move || deps_too>
                <h4 class="delivery-sub">"Dependencies"</h4>
                <p class="note gap-below">{DEPENDENCY_HINT}</p>
                <For each=move || 0..deps() key=|i| *i children=dep_row />
                <div class="row-actions">
                    <button class="btn small" type="button" prop:disabled=move || b.read_only.get()
                        on:click=move |_| b.edit("intune.dependencies".into(), |d| d.dependencies.push(new_dependency()))>"+ Dependency"</button>
                </div>
                <datalist id=list_id>
                    {move || suggestions.get().into_iter().map(|s| view! { <option value=s></option> }).collect_view()}
                </datalist>
            </Show>
        </div>
    }
}

/// `Vendor\App` of each package in the company's index named `company` (any company when
/// `None`), but `own`, sorted and once each.
pub fn package_names(company: Option<String>, own: Option<String>) -> Signal<Vec<String>> {
    let c = ctx();
    Signal::derive(move || {
        c.index.with(|i| {
            let Some(i) = i else { return Vec::new() };
            if company.as_ref().is_some_and(|n| *n != i.company) {
                return Vec::new();
            }
            let mut v: Vec<String> = i
                .entries
                .iter()
                .map(|e| format!("{}\\{}", e.vendor, e.app))
                .filter(|n| own.as_ref().is_none_or(|o| !o.eq_ignore_ascii_case(n)))
                .collect();
            v.sort_by_key(|s| s.to_lowercase());
            v.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
            v
        })
    })
}

/// The section for the open package, on the Publish step.
pub fn package_section() -> impl IntoView {
    let c = ctx();
    let b = Bind {
        get: Signal::derive(move || {
            c.project
                .with(|p| p.as_ref().map(|p| p.intune.clone()).unwrap_or_default())
        }),
        set: Callback::new(move |(key, f): (String, Edit)| {
            c.edit_at(key, move |p| f(&mut p.intune))
        }),
        read_only: Signal::derive(move || c.read_only()),
        live: true,
    };
    let own = c.project.with_untracked(|p| {
        p.as_ref()
            .map(|p| format!("{}\\{}", p.app.vendor, p.app.name))
    });
    let problems = move || {
        let list: Vec<_> = c.preview.with(|p| {
            p.iter()
                .flat_map(|p| p.diagnostics.iter())
                .filter(|d| d.location.starts_with("intune"))
                .cloned()
                .collect()
        });
        (!list.is_empty()).then(|| crate::steps::diag_list(list))
    };
    view! {
        <section class="group">
            <h3>"Delivery"</h3>
            <p class="note gap-below">"Sent with Publish to Intune. Assign the app to groups in the Intune admin center."</p>
            {problems}
            <div class="grid">
                {number_opt("Max run time (minutes)", "intune.max_run_minutes", |p| p.intune.max_run_minutes, |p, v| p.intune.max_run_minutes = v)}
                {select("Device restart", "intune.restart", RESTART,
                    |p| tag(&p.intune.restart.unwrap_or_default()),
                    |p, v| p.intune.restart = untag::<IntuneRestart>(&v).filter(|r| *r != IntuneRestart::BasedOnReturnCode))}
            </div>
            <p class="note">"Minimum requirements and dependencies are under Requirements and dependencies."</p>
            {lists(b, package_names(None, own), "delivery-packages", false)}
            <h4 class="delivery-sub">"Detection"</h4>
            <div class="toggles">
                {toggle("Use Intune's own detection rules when possible", "intune.native_detection", NATIVE_HINT,
                    |p| p.intune.native_detection == Some(true),
                    |p, v| p.intune.native_detection = v.then_some(true))}
            </div>
        </section>
    }
}

/// The Configuration Manager visibility choices, in the console's words.
pub const CM_VISIBILITY: &[(&str, &str)] = &[
    ("hidden", "Hidden"),
    ("normal", "Normal"),
    ("minimized", "Minimized"),
    ("maximized", "Maximized"),
];

/// The Configuration Manager restart choices, in the console's words.
pub const CM_RESTART: &[(&str, &str)] = &[
    (
        "based-on-exit-code",
        "Determine behavior based on return codes",
    ),
    ("no-action", "No specific action"),
    (
        "program-reboot",
        "The software install program might force a device restart",
    ),
    (
        "force-reboot",
        "Configuration Manager client will force a mandatory device restart",
    ),
];

/// What a client on a slow network does, in the console's words.
pub const CM_SLOW_NETWORK: &[(&str, &str)] = &[
    ("do-nothing", "Do not download content"),
    (
        "download",
        "Download content from distribution point and run locally",
    ),
];

/// An application of the Configuration Manager site, as `sccm_applications` lists it.
#[derive(Clone, PartialEq, serde::Deserialize)]
struct SiteApp {
    name: String,
    retired: bool,
}

/// The site's applications, read on request and shared by supersedence and dependencies,
/// so one reading serves both.
#[derive(Clone, Copy)]
struct SiteApps {
    apps: RwSignal<Vec<SiteApp>>,
    note: RwSignal<Option<Result<String, String>>>,
    reading: RwSignal<bool>,
}

fn site_apps() -> SiteApps {
    // Made under a root of their own, kept here for as long as the window runs: made under
    // the view that first asked, they would be disposed when that step is left, and the
    // next read of them would stop the whole front end.
    thread_local! {
        static APPS: std::cell::OnceCell<(Owner, SiteApps)> = const { std::cell::OnceCell::new() };
    }
    APPS.with(|a| {
        a.get_or_init(|| {
            // `new_root` also makes the new root the current owner; the view being built
            // must get its own back, or what it builds next has no context.
            let current = Owner::current();
            let owner = Owner::new_root(None);
            let apps = owner.with(|| SiteApps {
                apps: RwSignal::new(Vec::new()),
                note: RwSignal::new(None),
                reading: RwSignal::new(false),
            });
            if let Some(current) = current {
                current.set();
            }
            (owner, apps)
        })
        .1
    })
}

/// A collection of the Configuration Manager site, as `sccm_collections` lists it.
#[derive(Clone, PartialEq, serde::Deserialize)]
struct SiteCollection {
    name: String,
    kind: String,
    members: i64,
}

/// The site's collections, read on request, for every deployment row.
#[derive(Clone, Copy)]
struct SiteCollections {
    all: RwSignal<Vec<SiteCollection>>,
    /// The console folders under Device Collections and User Collections.
    device_folders: RwSignal<Vec<String>>,
    user_folders: RwSignal<Vec<String>>,
    /// The AD groups the site has discovered, as `DOMAIN\Group`.
    groups: RwSignal<Vec<String>>,
    /// What each reading came to, in the order they finished.
    notes: RwSignal<Vec<Result<String, String>>>,
    /// Readings not finished yet.
    pending: RwSignal<u8>,
}

fn site_collections() -> SiteCollections {
    // Under a root of their own, as `site_apps`: made under the view that first asked,
    // they would go when that step is left.
    thread_local! {
        static ALL: std::cell::OnceCell<(Owner, SiteCollections)> = const { std::cell::OnceCell::new() };
    }
    ALL.with(|a| {
        a.get_or_init(|| {
            let current = Owner::current();
            let owner = Owner::new_root(None);
            let all = owner.with(|| SiteCollections {
                all: RwSignal::new(Vec::new()),
                device_folders: RwSignal::new(Vec::new()),
                user_folders: RwSignal::new(Vec::new()),
                groups: RwSignal::new(Vec::new()),
                notes: RwSignal::new(Vec::new()),
                pending: RwSignal::new(0),
            });
            if let Some(current) = current {
                current.set();
            }
            (owner, all)
        })
        .1
    })
}

/// How many of `what` were read: `3 collections`.
fn counted(n: usize, one: &str, many: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    }
}

/// "Read from the site": the collections, the collection folders and the AD groups, read
/// side by side as each takes a while.
fn read_collections_button(c: crate::state::Ctx) -> impl IntoView {
    let s = site_collections();
    let read = move |_| {
        let Some(dir) = c.project_dir() else { return };
        s.pending.set(4);
        s.notes.set(Vec::new());
        let done = move |r: Result<String, String>| {
            s.notes.update(|n| n.push(r));
            s.pending.update(|p| *p = p.saturating_sub(1));
        };
        let d = dir.clone();
        leptos::task::spawn_local(async move {
            let r: Result<Vec<SiteCollection>, String> =
                crate::api::call("sccm_collections", serde_json::json!({ "project_dir": d })).await;
            done(r.map(|list| {
                let text = counted(list.len(), "collection", "collections");
                s.all.set(list);
                text
            }));
        });
        for (kind, list, one, many) in [
            (
                "device-collections",
                s.device_folders,
                "device collection folder",
                "device collection folders",
            ),
            (
                "user-collections",
                s.user_folders,
                "user collection folder",
                "user collection folders",
            ),
        ] {
            let d = dir.clone();
            leptos::task::spawn_local(async move {
                let r: Result<Vec<String>, String> = crate::api::call(
                    "sccm_folders",
                    serde_json::json!({ "project_dir": d, "kind": kind }),
                )
                .await;
                done(r.map(|l| {
                    let text = counted(l.len(), one, many);
                    list.set(l);
                    text
                }));
            });
        }
        leptos::task::spawn_local(async move {
            let r: Result<Vec<String>, String> =
                crate::api::call("sccm_ad_groups", serde_json::json!({ "project_dir": dir })).await;
            done(r.map(|l| {
                let text = counted(l.len(), "AD group", "AD groups");
                s.groups.set(l);
                text
            }));
        });
    };
    view! {
        <button class="btn small" type="button" title="Reads the site's device and user collections, their folders and the AD groups it has discovered"
            prop:disabled=move || s.pending.get() != 0 on:click=read>
            {move || if s.pending.get() > 0 { "Reading…" } else { "Read from the site" }}</button>
    }
}

/// What the last reading from the site came to.
fn site_collections_note() -> impl IntoView {
    let s = site_collections();
    move || {
        let notes = s.notes.get();
        let ok: Vec<String> = notes
            .iter()
            .filter_map(|r| r.as_ref().ok().cloned())
            .collect();
        let errors: Vec<String> = notes.into_iter().filter_map(Result::err).collect();
        view! {
            {(!ok.is_empty()).then(|| view! { <p class="hint">{format!("Read from the site: {}.", ok.join(", "))}</p> })}
            {errors.into_iter().map(|e| view! { <p class="field-error" role="alert">{e}</p> }).collect_view()}
        }
    }
}

/// "Read applications": asks the site for its applications.
fn read_apps_button(c: crate::state::Ctx) -> impl IntoView {
    let s = site_apps();
    let read = move |_| {
        let Some(dir) = c.project_dir() else { return };
        s.reading.set(true);
        s.note.set(None);
        leptos::task::spawn_local(async move {
            let r: Result<Vec<SiteApp>, String> = crate::api::call(
                "sccm_applications",
                serde_json::json!({ "project_dir": dir }),
            )
            .await;
            s.reading.set(false);
            s.note.set(Some(r.map(|list| {
                let text = match list.len() {
                    0 => "The site has no applications yet.".to_string(),
                    1 => "1 application read from the site.".to_string(),
                    n => format!("{n} applications read from the site."),
                };
                s.apps.set(list);
                text
            })));
        });
    };
    view! {
        <button class="btn small" type="button" title="Reads the applications of the Configuration Manager site, as the console lists them"
            prop:disabled=move || s.reading.get() on:click=read>
            {move || if s.reading.get() { "Reading…" } else { "Read applications" }}</button>
    }
}

/// What the last reading of the site's applications came to.
fn site_apps_note() -> impl IntoView {
    let s = site_apps();
    move || {
        s.note.get().map(|r| match r {
            Ok(t) => view! { <p class="hint">{t}</p> }.into_any(),
            Err(e) => view! { <p class="field-error" role="alert">{e}</p> }.into_any(),
        })
    }
}

/// A dropdown of every application read from the site, whatever the field beside it
/// holds; picking one gives its name to `pick`. Nothing until the site was read.
fn site_app_select(
    c: crate::state::Ctx,
    label: String,
    current: impl Fn() -> String + Copy + Send + Sync + 'static,
    pick: impl Fn(String) + Clone + Send + Sync + 'static,
) -> impl IntoView {
    let s = site_apps();
    move || {
        (!s.apps.with(Vec::is_empty)).then(|| {
            let pick = pick.clone();
            view! {
                <select aria-label=label.clone() prop:disabled=move || c.read_only()
                    prop:value=move || {
                        let n = current();
                        if s.apps.with(|l| l.iter().any(|a| a.name == n)) { n } else { String::new() }
                    }
                    on:change=move |ev| {
                        let v = event_target_value(&ev);
                        if !v.is_empty() { pick(v) }
                    }>
                    <option value="" disabled=true>"Pick an application…"</option>
                    {s.apps.get().into_iter().map(|a| {
                        let text = if a.retired { format!("{} (retired)", a.name) } else { a.name.clone() };
                        view! { <option value=a.name.clone()>{text}</option> }
                    }).collect_view()}
                </select>
            }
        })
    }
}

/// The diagnostics of the open package under `configmgr`.
fn configmgr_problems(c: crate::state::Ctx) -> impl IntoView {
    move || {
        let list: Vec<_> = c.preview.with(|p| {
            p.iter()
                .flat_map(|p| p.diagnostics.iter())
                .filter(|d| d.location.starts_with("configmgr"))
                .cloned()
                .collect()
        });
        (!list.is_empty()).then(|| crate::steps::diag_list(list))
    }
}

/// The Configuration Manager deployment type of the open package, on the Publish step:
/// what Publish-SCCM.ps1 gives it.
pub fn configmgr_deployment_type() -> impl IntoView {
    use adtwrap_types::{CmRestart, CmSlowNetwork, CmVisibility};
    let c = ctx();
    view! {
        <section class="group">
            <h3>"Deployment type"</h3>
            <p class="note gap-below">"Given to the PSADT deployment type by Publish-SCCM.ps1."</p>
            {configmgr_problems(c)}
            <div class="grid">
                {number_opt("Max run time (minutes)", "configmgr.max_run_minutes", |p| p.configmgr.max_run_minutes, |p, v| p.configmgr.max_run_minutes = v)}
                {number_opt("Estimated run time (minutes)", "configmgr.estimated_run_minutes", |p| p.configmgr.estimated_run_minutes, |p, v| p.configmgr.estimated_run_minutes = v)}
                {select("Installation program visibility", "configmgr.visibility", CM_VISIBILITY,
                    |p| tag(&p.configmgr.visibility.unwrap_or_default()),
                    |p, v| p.configmgr.visibility = untag::<CmVisibility>(&v).filter(|x| *x != CmVisibility::Hidden))}
                {select("Device restart", "configmgr.restart", CM_RESTART,
                    |p| tag(&p.configmgr.restart.unwrap_or_default()),
                    |p, v| p.configmgr.restart = untag::<CmRestart>(&v).filter(|x| *x != CmRestart::BasedOnExitCode))}
            </div>
            <p class="note">"Empty run times: 60 and 15 minutes."</p>
            <div class="toggles">
                {toggle("Allow users to view and interact with the installation", "configmgr.user_interaction",
                    "Only for an install in the system context.",
                    |p| p.configmgr.user_interaction,
                    |p, v| p.configmgr.user_interaction = v)}
            </div>
            <h4 class="delivery-sub">"Content"</h4>
            <div class="grid">
                {select("On a slow or unreliable network", "configmgr.slow_network", CM_SLOW_NETWORK,
                    |p| tag(&p.configmgr.slow_network.unwrap_or_default()),
                    |p, v| p.configmgr.slow_network = untag::<CmSlowNetwork>(&v).filter(|x| *x != CmSlowNetwork::DoNothing))}
            </div>
            <div class="toggles">
                {toggle("Allow a fallback source location for content", "configmgr.content_fallback",
                    "Clients may get the content from a distribution point outside their boundary group.",
                    |p| p.configmgr.content_fallback,
                    |p, v| p.configmgr.content_fallback = v)}
                {toggle("Allow clients to share content on the same subnet", "configmgr.branch_cache",
                    "BranchCache.",
                    |p| p.configmgr.branch_cache,
                    |p, v| p.configmgr.branch_cache = v)}
            </div>
            <p class="note">"Minimum requirements and dependencies are under Requirements and dependencies."</p>
        </section>
    }
}

/// The applications the open package supersedes in Configuration Manager.
pub fn configmgr_supersedence() -> impl IntoView {
    use adtwrap_types::CmSupersedence;
    let c = ctx();
    let sups = move || {
        c.project
            .with(|p| p.as_ref().map_or(0, |p| p.configmgr.supersedes.len()))
    };
    // One superseded application: its name, a switch, Remove.
    let row = move |i: usize| {
        let key = format!("configmgr.supersedes[{i}]");
        let (k1, k2, k3, k4) = (key.clone(), key.clone(), key.clone(), key.clone());
        let name = move || {
            c.project.with(|p| {
                p.as_ref()
                    .and_then(|p| p.configmgr.supersedes.get(i).map(|s| s.application.clone()))
                    .unwrap_or_default()
            })
        };
        let flag = move || {
            c.project.with(|p| {
                p.as_ref()
                    .is_some_and(|p| p.configmgr.supersedes.get(i).is_some_and(|s| s.uninstall))
            })
        };
        view! {
            <div class="delivery-item" data-key=key>
                <div class="item-head">
                    <b>{format!("Supersedes {}", i + 1)}</b><span class="spacer"></span>
                    <button aria-label=format!("Remove supersedence {}", i + 1) class="btn small" type="button" prop:disabled=move || c.read_only()
                        on:click=move |_| c.edit_at(k1.clone(), move |p| {
                            let cm = &mut p.configmgr;
                            if i < cm.supersedes.len() { cm.supersedes.remove(i); }
                        })>"Remove"</button>
                </div>
                <div class="grid">
                    <div class="field wide">
                        <label>"Application name in Configuration Manager"</label>
                        <div class="row-actions">
                            <input type="text" aria-label=format!("Supersedes {} application", i + 1)
                                prop:value=name prop:readOnly=move || c.read_only()
                                on:input=move |ev| {
                                    let v = event_target_value(&ev);
                                    c.edit_at(k2.clone(), move |p| {
                                        if let Some(s) = p.configmgr.supersedes.get_mut(i) { s.application = v; }
                                    })
                                } />
                            {site_app_select(c, format!("Supersedes {} application from the site", i + 1), name, move |v| {
                                c.edit_at(k4.clone(), move |p| {
                                    if let Some(s) = p.configmgr.supersedes.get_mut(i) { s.application = v; }
                                })
                            })}
                        </div>
                    </div>
                    <label class="toggle">
                        <input type="checkbox" prop:checked=flag prop:disabled=move || c.read_only()
                            on:change=move |ev| {
                                let v = event_target_checked(&ev);
                                c.edit_at(k3.clone(), move |p| {
                                    if let Some(s) = p.configmgr.supersedes.get_mut(i) { s.uninstall = v; }
                                })
                            } />
                        <span>"Uninstall it first"<small>"Off: this app upgrades it."</small></span>
                    </label>
                </div>
            </div>
        }
    };
    view! {
        <section class="group">
            <h3>"Supersedence"</h3>
            <p class="note gap-below">"Every deployment type of the application named is superseded. Read applications lists the site's, to pick from."</p>
            <For each=move || 0..sups() key=|i| *i children=row />
            <div class="row-actions">
                <button class="btn small" type="button" prop:disabled=move || c.read_only()
                    on:click=move |_| c.edit_at("configmgr.supersedes", |p| p.configmgr.supersedes.push(CmSupersedence::default()))>"+ Superseded application"</button>
                {read_apps_button(c)}
            </div>
            {site_apps_note()}
        </section>
    }
}

/// The deployment purposes, in the console's words.
const CM_PURPOSE: &[(&str, &str)] = &[("available", "Available"), ("required", "Required")];

/// What the user sees of a deployment, in the console's words.
const CM_NOTIFICATION: &[(&str, &str)] = &[
    (
        "display-all",
        "Display in Software Center and show all notifications",
    ),
    (
        "display-software-center-only",
        "Display in Software Center, and only show notifications for computer restarts",
    ),
    ("hide-all", "Hide in Software Center and all notifications"),
];

/// What a new collection holds.
const CM_KIND: &[(&str, &str)] = &[("device", "Devices"), ("user", "Users")];

/// The collections the open package is deployed to by Publish-SCCM.ps1.
pub fn configmgr_deployments() -> impl IntoView {
    use adtwrap_types::{
        CmCollectionKind, CmDeployment, CmNewCollection, CmNotification, CmPurpose,
    };
    let c = ctx();
    let s = site_collections();
    let count = move || {
        c.project
            .with(|p| p.as_ref().map_or(0, |p| p.configmgr.deployments.len()))
    };
    let get = move |i: usize| {
        c.project.with(|p| {
            p.as_ref()
                .and_then(|p| p.configmgr.deployments.get(i).cloned())
                .unwrap_or_default()
        })
    };
    let row = move |i: usize| {
        let key = format!("configmgr.deployments[{i}]");
        let remove_key = key.clone();
        let set = move |f: fn(&mut CmDeployment, String), v: String| {
            c.edit_at(format!("configmgr.deployments[{i}]"), move |p| {
                if let Some(d) = p.configmgr.deployments.get_mut(i) {
                    f(d, v)
                }
            })
        };
        let flag = move |f: fn(&mut CmDeployment, bool), v: bool| {
            c.edit_at(format!("configmgr.deployments[{i}]"), move |p| {
                if let Some(d) = p.configmgr.deployments.get_mut(i) {
                    f(d, v)
                }
            })
        };
        let required = move || get(i).purpose == CmPurpose::Required;
        // The collection to make when the site has none of that name.
        let new_on = move || get(i).create.is_some();
        let new_get = move || get(i).create.unwrap_or_default();
        let new_set = move |f: fn(&mut CmNewCollection, String), v: String| {
            c.edit_at(format!("configmgr.deployments[{i}].create"), move |p| {
                if let Some(n) = p
                    .configmgr
                    .deployments
                    .get_mut(i)
                    .and_then(|d| d.create.as_mut())
                {
                    f(n, v)
                }
            })
        };
        let kind_key = move || crate::widgets::tag(&new_get().kind);
        let limit_picker = move || {
            let kind = kind_key();
            let list: Vec<SiteCollection> = s
                .all
                .with(|l| l.iter().filter(|x| x.kind == kind).cloned().collect());
            (!list.is_empty()).then(|| view! {
                <select aria-label=format!("Deployment {} limiting collection from the site", i + 1) prop:disabled=move || c.read_only()
                    prop:value=move || {
                        let n = new_get().limiting().to_string();
                        if s.all.with(|l| l.iter().any(|x| x.name == n)) { n } else { String::new() }
                    }
                    on:change=move |ev| {
                        let v = event_target_value(&ev);
                        if !v.is_empty() { new_set(|n, v| n.limiting = Some(v), v) }
                    }>
                    <option value="" disabled=true>"Pick a collection…"</option>
                    {list.into_iter().map(|x| view! { <option value=x.name.clone()>{x.name.clone()}</option> }).collect_view()}
                </select>
            })
        };
        let folders = move || {
            if new_get().kind == CmCollectionKind::User {
                s.user_folders.get()
            } else {
                s.device_folders.get()
            }
        };
        let folder_picker = move || {
            let list = folders();
            (!list.is_empty()).then(|| view! {
                <select aria-label=format!("Deployment {} collection folder from the site", i + 1) prop:disabled=move || c.read_only()
                    prop:value=move || {
                        let f = new_get().folder.unwrap_or_default();
                        if f.trim().is_empty() { "\u{0}root".to_string() }
                        else if folders().contains(&f) { f }
                        else { String::new() }
                    }
                    on:change=move |ev| {
                        let v = event_target_value(&ev);
                        if v.is_empty() { return; }
                        new_set(|n, v| n.folder = (v != "\u{0}root").then_some(v), v)
                    }>
                    <option value="" disabled=true>"Pick a folder…"</option>
                    <option value="\u{0}root">"(Root)"</option>
                    {list.into_iter().map(|f| view! { <option value=f.clone()>{f.clone()}</option> }).collect_view()}
                </select>
            })
        };
        let groups = move || new_get().ad_groups.len();
        let group_row = move |j: usize| {
            let at = format!("configmgr.deployments[{i}].create.ad_groups[{j}]");
            let group = move || new_get().ad_groups.get(j).cloned().unwrap_or_default();
            let set_group = move |v: String| {
                c.edit_at(
                    format!("configmgr.deployments[{i}].create.ad_groups[{j}]"),
                    move |p| {
                        if let Some(g) = p
                            .configmgr
                            .deployments
                            .get_mut(i)
                            .and_then(|d| d.create.as_mut())
                            .and_then(|n| n.ad_groups.get_mut(j))
                        {
                            *g = v
                        }
                    },
                )
            };
            let pick = move || {
                (!s.groups.with(Vec::is_empty)).then(|| view! {
                    <select aria-label=format!("Deployment {} AD group {} from the site", i + 1, j + 1) prop:disabled=move || c.read_only()
                        prop:value=move || {
                            let g = group();
                            if s.groups.with(|l| l.contains(&g)) { g } else { String::new() }
                        }
                        on:change=move |ev| {
                            let v = event_target_value(&ev);
                            if !v.is_empty() { set_group(v) }
                        }>
                        <option value="" disabled=true>"Pick an AD group…"</option>
                        {s.groups.get().into_iter().map(|g| view! { <option value=g.clone()>{g.clone()}</option> }).collect_view()}
                    </select>
                })
            };
            view! {
                <div class="row-actions" data-key=at>
                    <input type="text" class="mono" placeholder="DOMAIN\\Group" aria-label=format!("Deployment {} AD group {}", i + 1, j + 1)
                        prop:value=group prop:readOnly=move || c.read_only()
                        on:input=move |ev| set_group(event_target_value(&ev)) />
                    {pick}
                    <button aria-label="Remove this group" class="btn small" type="button" prop:disabled=move || c.read_only()
                        on:click=move |_| c.edit_at(format!("configmgr.deployments[{i}].create.ad_groups"), move |p| {
                            if let Some(n) = p.configmgr.deployments.get_mut(i).and_then(|d| d.create.as_mut())
                                && j < n.ad_groups.len()
                            {
                                n.ad_groups.remove(j);
                            }
                        })>"Remove"</button>
                </div>
            }
        };
        let picker = move || {
            (!s.all.with(Vec::is_empty)).then(|| {
                let group = |kind: &'static str, label: &'static str| {
                    let list: Vec<SiteCollection> = s.all.with(|l| l.iter().filter(|x| x.kind == kind).cloned().collect());
                    (!list.is_empty()).then(|| view! {
                        <optgroup label=label>
                            {list.into_iter().map(|x| {
                                let text = format!("{} ({} member{})", x.name, x.members, if x.members == 1 { "" } else { "s" });
                                view! { <option value=x.name.clone()>{text}</option> }
                            }).collect_view()}
                        </optgroup>
                    })
                };
                view! {
                    <select aria-label=format!("Deployment {} collection from the site", i + 1) prop:disabled=move || c.read_only()
                        prop:value=move || {
                            let n = get(i).collection;
                            if s.all.with(|l| l.iter().any(|x| x.name == n)) { n } else { String::new() }
                        }
                        on:change=move |ev| {
                            let v = event_target_value(&ev);
                            if !v.is_empty() { set(|d, v| d.collection = v, v) }
                        }>
                        <option value="" disabled=true>"Pick a collection…"</option>
                        {group("device", "Device collections")}
                        {group("user", "User collections")}
                    </select>
                }
            })
        };
        view! {
            <div class="delivery-item" data-key=key.clone()>
                <div class="item-head">
                    <b>{format!("Deployment {}", i + 1)}</b><span class="spacer"></span>
                    <button aria-label=format!("Remove deployment {}", i + 1) class="btn small" type="button" prop:disabled=move || c.read_only()
                        on:click=move |_| c.edit_at(remove_key.clone(), move |p| {
                            if i < p.configmgr.deployments.len() { p.configmgr.deployments.remove(i); }
                        })>"Remove"</button>
                </div>
                <div class="grid">
                    <div class="field wide">
                        <label>"Collection"</label>
                        <div class="row-actions">
                            <input type="text" aria-label=format!("Deployment {} collection", i + 1)
                                prop:value=move || get(i).collection prop:readOnly=move || c.read_only()
                                on:input=move |ev| set(|d, v| d.collection = v, event_target_value(&ev)) />
                            {picker}
                        </div>
                    </div>
                    <div class="field">
                        <label>"Purpose"</label>
                        <select aria-label=format!("Deployment {} purpose", i + 1) prop:disabled=move || c.read_only()
                            prop:value=move || crate::widgets::tag(&get(i).purpose)
                            on:change=move |ev| set(|d, v| {
                                d.purpose = crate::widgets::untag::<CmPurpose>(&v).unwrap_or_default();
                                if d.purpose == CmPurpose::Available {
                                    d.deadline_days = None;
                                    d.override_service_window = false;
                                    d.reboot_outside_service_window = false;
                                }
                            }, event_target_value(&ev))>
                            {CM_PURPOSE.iter().map(|(v, t)| view! { <option value=*v>{*t}</option> }).collect_view()}
                        </select>
                    </div>
                    <div class="field">
                        <label>"User experience"</label>
                        <select aria-label=format!("Deployment {} notifications", i + 1) prop:disabled=move || c.read_only()
                            prop:value=move || crate::widgets::tag(&get(i).notification)
                            on:change=move |ev| set(|d, v| d.notification = crate::widgets::untag::<CmNotification>(&v).unwrap_or_default(), event_target_value(&ev))>
                            {CM_NOTIFICATION.iter().map(|(v, t)| view! { <option value=*v>{*t}</option> }).collect_view()}
                        </select>
                    </div>
                    <Show when=required>
                        <div class="field">
                            <label>"Deadline (days after the publish)"</label>
                            <input type="number" min="0" placeholder="0: as soon as possible" aria-label=format!("Deployment {} deadline in days", i + 1)
                                prop:value=move || get(i).deadline_days.map(|d| d.to_string()).unwrap_or_default()
                                prop:readOnly=move || c.read_only()
                                on:input=move |ev| set(|d, v| d.deadline_days = v.trim().parse().ok(), event_target_value(&ev)) />
                        </div>
                        <label class="toggle">
                            <input type="checkbox" prop:checked=move || get(i).override_service_window prop:disabled=move || c.read_only()
                                on:change=move |ev| flag(|d, v| d.override_service_window = v, event_target_checked(&ev)) />
                            <span>"Install outside maintenance windows"<small>"Software installation outside the device's maintenance windows."</small></span>
                        </label>
                        <label class="toggle">
                            <input type="checkbox" prop:checked=move || get(i).reboot_outside_service_window prop:disabled=move || c.read_only()
                                on:change=move |ev| flag(|d, v| d.reboot_outside_service_window = v, event_target_checked(&ev)) />
                            <span>"Restart outside maintenance windows"<small>"A system restart, if needed, outside the maintenance windows."</small></span>
                        </label>
                    </Show>
                </div>
                <div class="toggles mt-10">
                    <label class="toggle">
                        <input type="checkbox" prop:checked=new_on prop:disabled=move || c.read_only()
                            on:change=move |ev| {
                                let on = event_target_checked(&ev);
                                c.edit_at(format!("configmgr.deployments[{i}].create"), move |p| {
                                    if let Some(d) = p.configmgr.deployments.get_mut(i) {
                                        d.create = on.then(CmNewCollection::default);
                                    }
                                })
                            } />
                        <span>"Make the collection when the site has none of that name"<small>"Publish-SCCM.ps1 makes it before it deploys; a collection that is there is used as it is."</small></span>
                    </label>
                </div>
                <Show when=new_on>
                    <div class="grid" data-key=format!("configmgr.deployments[{i}].create")>
                        <div class="field">
                            <label>"Collection of"</label>
                            <select aria-label=format!("Deployment {} new collection of", i + 1) prop:disabled=move || c.read_only()
                                prop:value=kind_key
                                on:change=move |ev| new_set(|n, v| n.kind = crate::widgets::untag::<CmCollectionKind>(&v).unwrap_or_default(), event_target_value(&ev))>
                                {CM_KIND.iter().map(|(v, t)| view! { <option value=*v>{*t}</option> }).collect_view()}
                            </select>
                        </div>
                        <div class="field wide">
                            <label>"Limited to"</label>
                            <div class="row-actions">
                                <input type="text" aria-label=format!("Deployment {} limiting collection", i + 1)
                                    placeholder=move || if new_get().kind == CmCollectionKind::User { "All Users" } else { "All Systems" }
                                    prop:value=move || new_get().limiting.unwrap_or_default() prop:readOnly=move || c.read_only()
                                    on:input=move |ev| new_set(|n, v| n.limiting = (!v.trim().is_empty()).then_some(v), event_target_value(&ev)) />
                                {limit_picker}
                            </div>
                        </div>
                        <div class="field wide" data-key=format!("configmgr.deployments[{i}].create.folder")>
                            <label>"Folder"</label>
                            <div class="row-actions">
                                <input type="text" aria-label=format!("Deployment {} collection folder", i + 1)
                                    placeholder=move || if new_get().kind == CmCollectionKind::User { "User Collections root" } else { "Device Collections root" }
                                    prop:value=move || new_get().folder.unwrap_or_default() prop:readOnly=move || c.read_only()
                                    on:input=move |ev| new_set(|n, v| n.folder = (!v.trim().is_empty()).then_some(v), event_target_value(&ev)) />
                                {folder_picker}
                            </div>
                            <span class="inherit">"Under Assets and Compliance › Device Collections or User Collections; missing folders are made. {vendor} and {name} are the package's."</span>
                        </div>
                    </div>
                    <h4 class="delivery-sub">"AD groups"</h4>
                    <p class="note gap-below">{move || if new_get().kind == CmCollectionKind::User {
                        "Each group's users join through a query rule on SMS_R_User.SecurityGroupName."
                    } else {
                        "Each group's computers join through a query rule on SMS_R_System.SystemGroupName."
                    }}" Configuration Manager must have discovered the group's members."</p>
                    <For each=move || 0..groups() key=|j| *j children=group_row />
                    <div class="row-actions">
                        <button class="btn small" type="button" prop:disabled=move || c.read_only()
                            on:click=move |_| new_set(|n, _| n.ad_groups.push(String::new()), String::new())>"+ AD group"</button>
                    </div>
                </Show>
            </div>
        }
    };
    view! {
        <section class="group">
            <h3>"Deployments"</h3>
            <p class="note gap-below">"Made by Publish-SCCM.ps1 once the application is distributed, each available from the publish. A collection the site does not have is made when its row says so; otherwise the publish stops before it copies anything."</p>
            <For each=move || 0..count() key=|i| *i children=row />
            <div class="row-actions">
                <button class="btn small" type="button" prop:disabled=move || c.read_only()
                    on:click=move |_| c.edit_at("configmgr.deployments", |p| p.configmgr.deployments.push(CmDeployment::default()))>"+ Deployment"</button>
                {read_collections_button(c)}
            </div>
            {site_collections_note()}
        </section>
    }
}

/// What `[intune]` and `[configmgr]` still hold from an earlier adtwrap, one line per tool.
fn kept_per_tool(p: &adtwrap_types::Project) -> Vec<String> {
    let value = |what: &str, v: Option<u32>, unit: &str| v.map(|v| format!("{what} {v}{unit}"));
    let deps = |n: usize| match n {
        0 => None,
        1 => Some("1 dependency".to_string()),
        n => Some(format!("{n} dependencies")),
    };
    let i = &p.intune;
    let c = &p.configmgr;
    let intune: Vec<String> = [
        value("free disk space", i.min_free_disk_mb, " MB"),
        value("physical memory", i.min_memory_mb, " MB"),
        value("processors", i.min_processors, ""),
        value("CPU speed", i.min_cpu_mhz, " MHz"),
        deps(i.dependencies.len()),
    ]
    .into_iter()
    .flatten()
    .collect();
    let cm: Vec<String> = [
        value("free disk space", c.min_free_disk_mb, " MB"),
        value("physical memory", c.min_memory_mb, " MB"),
        value("processors", c.min_processors, ""),
        deps(c.dependencies.len()),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut out = Vec::new();
    if !intune.is_empty() {
        out.push(format!("Intune: {}", intune.join(", ")));
    }
    if !cm.is_empty() {
        out.push(format!("Configuration Manager: {}", cm.join(", ")));
    }
    out
}

/// The requirements and dependencies every deployment tool gets, on the Publish step.
pub fn shared_section() -> impl IntoView {
    use adtwrap_types::Dependency;
    let c = ctx();
    let deps = move || {
        c.project
            .with(|p| p.as_ref().map_or(0, |p| p.dependencies.len()))
    };
    let kept = Memo::new(move |_| {
        c.project
            .with(|p| p.as_ref().map(kept_per_tool).unwrap_or_default())
    });
    let own = c.project.with_untracked(|p| {
        p.as_ref()
            .map(|p| format!("{}\\{}", p.app.vendor, p.app.name))
    });
    let suggestions = package_names(None, own);
    let problems = move || {
        let list: Vec<_> = c.preview.with(|p| {
            p.iter()
                .flat_map(|p| p.diagnostics.iter())
                .filter(|d| {
                    d.location.starts_with("requirements") || d.location.starts_with("dependencies")
                })
                .cloned()
                .collect()
        });
        (!list.is_empty()).then(|| crate::steps::diag_list(list))
    };
    let dep = move |i: usize, f: fn(&Dependency) -> Option<String>| {
        c.project.with(|p| {
            p.as_ref()
                .and_then(|p| p.dependencies.get(i))
                .and_then(f)
                .unwrap_or_default()
        })
    };
    // One text field of a dependency; empty is not given.
    let field = move |i: usize,
                      label: &'static str,
                      name: &'static str,
                      placeholder: &'static str,
                      list: Option<&'static str>,
                      get: fn(&Dependency) -> Option<String>,
                      set: fn(&mut Dependency, Option<String>)| {
        let key = format!("dependencies[{i}].{name}");
        let k = key.clone();
        view! {
            <div class="field" data-key=key>
                <label>{label}</label>
                <input type="text" class="mono" aria-label=format!("Dependency {} {}", i + 1, label)
                    list=list placeholder=placeholder
                    prop:value=move || dep(i, get)
                    prop:readOnly=move || c.read_only()
                    on:input=move |ev| {
                        let v = event_target_value(&ev);
                        let v = (!v.is_empty()).then_some(v);
                        c.edit_at(k.clone(), move |p| if let Some(d) = p.dependencies.get_mut(i) { set(d, v) });
                    } />
            </div>
        }
    };
    // A package named that the company's index does not hold: neither tool finds it there.
    let missing = move |i: usize| {
        let name = dep(i, |d| d.package.clone());
        let parts: Vec<&str> = name
            .split(['\\', '/'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !(2..=3).contains(&parts.len())
            || (!dep(i, |d| d.intune_app_id.clone()).is_empty()
                && !dep(i, |d| d.configmgr_application.clone()).is_empty())
        {
            return None;
        }
        c.index.with(|ix| {
            let ix = ix.as_ref()?;
            let found = ix.entries.iter().any(|e| {
                e.vendor.eq_ignore_ascii_case(parts[0])
                    && e.app.eq_ignore_ascii_case(parts[1])
                    && parts.get(2).is_none_or(|v| e.version.eq_ignore_ascii_case(v))
            });
            (!found).then(|| {
                format!("No package {name} in this company: a tool without its app id or application does not get this dependency.")
            })
        })
    };
    let intune = Memo::new(move |_| c.features().intune);
    let sccm = Memo::new(move |_| c.features().sccm);
    let row = move |i: usize| {
        let at = format!("dependencies[{i}]");
        let (k1, k2) = (at.clone(), format!("{at}.auto_install"));
        let k3 = format!("{at}.configmgr_application");
        view! {
            <div class="delivery-item" data-key=at>
                <div class="item-head">
                    <b>{format!("Dependency {}", i + 1)}</b><span class="spacer"></span>
                    <button aria-label=format!("Remove dependency {}", i + 1) class="btn small" type="button" prop:disabled=move || c.read_only()
                        on:click=move |_| c.edit_at(k1.clone(), move |p| if i < p.dependencies.len() { p.dependencies.remove(i); })>"Remove"</button>
                </div>
                <div class="grid">
                    {field(i, "Package", "package", "Vendor\\App or Vendor\\App\\Version", Some("shared-packages"),
                        |d| d.package.clone(), |d, v| d.package = v)}
                    <Show when=move || intune.get()>
                        {field(i, "Intune app id", "intune_app_id", "Optional", None,
                            |d| d.intune_app_id.clone(), |d, v| d.intune_app_id = v)}
                    </Show>
                    <Show when=move || sccm.get()>
                        {field(i, "Configuration Manager application", "configmgr_application", "Optional", None,
                            |d| d.configmgr_application.clone(), |d, v| d.configmgr_application = v)}
                        {site_app_select(c, format!("Dependency {} Configuration Manager application from the site", i + 1),
                            move || dep(i, |d| d.configmgr_application.clone()),
                            { let k3 = k3.clone(); move |v| c.edit_at(k3.clone(), move |p| if let Some(d) = p.dependencies.get_mut(i) { d.configmgr_application = Some(v) }) })}
                    </Show>
                    <label class="toggle">
                        <input type="checkbox"
                            prop:checked=move || c.project.with(|p| p.as_ref().and_then(|p| p.dependencies.get(i)).is_some_and(|d| d.auto_install))
                            prop:disabled=move || c.read_only()
                            on:change=move |ev| {
                                let v = event_target_checked(&ev);
                                c.edit_at(k2.clone(), move |p| if let Some(d) = p.dependencies.get_mut(i) { d.auto_install = v });
                            } />
                        <span>"Install it automatically"<small>"Off: the app waits until it is there."</small></span>
                    </label>
                </div>
                {move || missing(i).map(|m| view! { <p class="warn-text">{m}</p> })}
            </div>
        }
    };
    view! {
        <section class="group" data-feature="requirements">
            <h3>"Requirements and dependencies"</h3>
            <p class="note gap-below">"For every deployment tool."</p>
            {problems}
            <Show when=move || kept.with(|k| !k.is_empty())>
                <div class="delivery-item" data-key="requirements">
                    <p class="warn-text">"Still kept per tool by an earlier adtwrap:"</p>
                    <ul>
                        {move || kept.get().into_iter().map(|l| view! { <li>{l}</li> }).collect_view()}
                    </ul>
                    <p class="note">"Moved here, every tool gets them; where Intune and Configuration Manager differ, the stricter requirement is kept."</p>
                    <div class="row-actions">
                        <button class="btn small" type="button" prop:disabled=move || c.read_only()
                            on:click=move |_| c.edit(|p| p.move_tool_requirements())>"Move them here"</button>
                    </div>
                </div>
            </Show>
            <h4 class="delivery-sub">"Minimum requirements"</h4>
            <p class="note gap-below">"Empty: not required."</p>
            <div class="grid">
                {number_opt("Free disk space (MB)", "requirements.min_free_disk_mb", |p| p.requirements.min_free_disk_mb, |p, v| p.requirements.min_free_disk_mb = v)}
                {number_opt("Physical memory (MB)", "requirements.min_memory_mb", |p| p.requirements.min_memory_mb, |p, v| p.requirements.min_memory_mb = v)}
                {number_opt("Processors", "requirements.min_processors", |p| p.requirements.min_processors, |p, v| p.requirements.min_processors = v)}
                {number_opt("CPU speed (MHz)", "requirements.min_cpu_mhz", |p| p.requirements.min_cpu_mhz, |p, v| p.requirements.min_cpu_mhz = v)}
            </div>
            <Show when=move || intune.get() && sccm.get()>
                <p class="note">"CPU speed is for Intune only; Configuration Manager has no rule for it."</p>
            </Show>
            <h4 class="delivery-sub">"Dependencies"</h4>
            <p class="note gap-below">"Apps that must be on the device first. Intune finds a package as its newest version published from adtwrap; Configuration Manager as the application the package's Publish-SCCM.ps1 creates. Publish it first. An Intune app id or a Configuration Manager application is used in that tool instead."</p>
            <For each=move || 0..deps() key=|i| *i children=row />
            <div class="row-actions">
                <button class="btn small" type="button" prop:disabled=move || c.read_only()
                    on:click=move |_| c.edit_at("dependencies", |p| p.dependencies.push(Dependency { package: Some(String::new()), auto_install: true, ..Default::default() }))>"+ Dependency"</button>
                <Show when=move || sccm.get()>{read_apps_button(c)}</Show>
            </div>
            <Show when=move || sccm.get()>{site_apps_note()}</Show>
            <datalist id="shared-packages">
                {move || suggestions.get().into_iter().map(|s| view! { <option value=s></option> }).collect_view()}
            </datalist>
        </section>
    }
}
