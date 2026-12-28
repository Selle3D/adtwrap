//! Dialogs: new package, new version, add company, and the document viewer.

use adtwrap_types::{Arch, InstallAs};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};

use crate::api;
use crate::dto::*;
use crate::md;
use crate::state::{Modal, View, ctx};
use crate::widgets::{bytes, tag, untag};

#[component]
pub fn Modals() -> impl IntoView {
    let c = ctx();
    move || match c.modal.get() {
        Modal::None => ().into_any(),
        Modal::NewPackage { installer, vendor } => new_package(installer, vendor).into_any(),
        Modal::NewVersion { project_dir, from } => new_version(project_dir, from).into_any(),
        Modal::CreateCompany => create_company().into_any(),
        Modal::FindCompanies { folder } => find_companies(folder).into_any(),
        Modal::Doc(path) => doc(path).into_any(),
        Modal::Confirm {
            title,
            text,
            ok,
            undoable,
            danger,
        } => confirm(title, text, ok, undoable, danger).into_any(),
        Modal::SignIn {
            project_dir,
            url,
            test,
        } => sign_in(project_dir, url, test).into_any(),
    }
}

/// The SignServer user name and password for one build. Nothing is kept after it.
fn sign_in(project_dir: String, url: String, test: bool) -> impl IntoView {
    let c = ctx();
    let user = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let shown = StoredValue::new((project_dir, url.clone()));
    let go = move || {
        let u = user.get_untracked();
        if u.trim().is_empty() {
            return;
        }
        let (project_dir, url) = shown.get_value();
        c.sign_in.set_value(Some(crate::state::SignIn {
            project_dir,
            url,
            user: u,
            password: password.get_untracked(),
        }));
        password.set(String::new());
        close();
        if test {
            c.build_and_test();
        } else {
            c.build();
        }
    };
    let body = view! {
        <p style="margin:0">"The scripts are signed by SignServer at "<code>{url}</code>". The password is used for this build only and is not saved."</p>
        <form class="grid gap-above" on:submit=move |ev| { ev.prevent_default(); go(); }>
            <div class="field wide"><label for="signin-user">"User name"</label>
                <input id="signin-user" type="text" autocomplete="username" data-autofocus=""
                    prop:value=user on:input=move |ev| user.set(event_target_value(&ev)) /></div>
            <div class="field wide"><label for="signin-password">"Password"</label>
                <input id="signin-password" type="password" autocomplete="current-password"
                    prop:value=password on:input=move |ev| password.set(event_target_value(&ev)) /></div>
            <button type="submit" hidden=true></button>
        </form>
    };
    let footer = view! {
        // Why the button that goes ahead is off.
        <span class="hint">{move || user.get().trim().is_empty().then_some("Enter the user name to go on.")}</span>
        <button class="btn" type="button" on:click=|_| close()>"Cancel"</button>
        <button class="btn primary" type="button" prop:disabled=move || user.get().trim().is_empty()
            on:click=move |_| go()>{if test { "Sign, build and test" } else { "Sign and build" }}</button>
    };
    dialog("Sign in to SignServer".to_string(), false, body, footer)
}

/// A question before a change of many things at once, or one that cannot be taken back.
/// The dialog starts on the button that goes ahead.
fn confirm(title: String, text: String, ok: String, undoable: bool, danger: bool) -> impl IntoView {
    let c = ctx();
    let body = view! {
        <p style="margin:0;white-space:pre-wrap">{text}</p>
        {undoable.then(|| view! { <p class="hint gap-above">"You can take it back with Undo (Ctrl+Z)."</p> })}
    };
    // What Undo takes back starts on the button that goes ahead; what it does not, on
    // Cancel, so a quick Enter does not publish or install.
    let footer = view! {
        <span class="hint"></span>
        <button class="btn" type="button" data-autofocus=(!undoable).then_some("") on:click=|_| close()>"Cancel"</button>
        <button class="btn primary" class:danger=danger type="button" data-autofocus=undoable.then_some("") on:click=move |_| c.confirmed()>{ok}</button>
    };
    dialog(title, false, body, footer)
}

/// What Tab moves between in a dialog.
const FOCUSABLE: &str = "input:not([type=hidden]):not([disabled]), select:not([disabled]), textarea:not([disabled]), button:not([disabled]), a[href], [tabindex]:not([tabindex='-1'])";

fn focusables(root: &web_sys::Element) -> Vec<web_sys::HtmlElement> {
    use wasm_bindgen::JsCast;
    let Ok(list) = root.query_selector_all(FOCUSABLE) else {
        return Vec::new();
    };
    (0..list.length())
        .filter_map(|i| list.item(i)?.dyn_into::<web_sys::HtmlElement>().ok())
        // Hidden ones (a closed fold, display:none) take no focus.
        .filter(|e| e.offset_parent().is_some())
        .collect()
}

/// The element a dialog starts on: one marked `data-autofocus`, else its first field, else
/// the button that goes ahead, else Close.
fn first_focus(root: &web_sys::Element) -> Option<web_sys::HtmlElement> {
    use wasm_bindgen::JsCast;
    let pick = |sel: &str| {
        root.query_selector(sel)
            .ok()
            .flatten()
            .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
    };
    pick("[data-autofocus]")
        .or_else(|| {
            pick(".body input:not([type=hidden]):not([disabled]), .body select:not([disabled]), .body textarea:not([disabled])")
        })
        .or_else(|| pick("footer .btn.primary:not([disabled])"))
        .or_else(|| pick("header button"))
}

fn active_element() -> Option<web_sys::HtmlElement> {
    use wasm_bindgen::JsCast;
    web_sys::window()?
        .document()?
        .active_element()?
        .dyn_into::<web_sys::HtmlElement>()
        .ok()
}

/// The keys of a dialog: Escape closes it, Tab stays inside it, and Enter in a one-line
/// field presses the button that goes ahead, unless that button is off (the dialog is busy,
/// or something is missing).
fn dialog_keys(ev: web_sys::KeyboardEvent, root: Option<web_sys::HtmlElement>) {
    use wasm_bindgen::JsCast;
    let Some(root) = root else { return };
    match ev.key().as_str() {
        "Escape" => {
            ev.prevent_default();
            close();
        }
        "Tab" => {
            let all = focusables(&root);
            let (Some(first), Some(last)) = (all.first(), all.last()) else {
                ev.prevent_default();
                return;
            };
            let active = active_element();
            let inside = active
                .as_ref()
                .is_some_and(|a| root.contains(Some(a.unchecked_ref())));
            let target = if !inside {
                Some(first)
            } else if ev.shift_key() && active.as_ref() == Some(first) {
                Some(last)
            } else if !ev.shift_key() && active.as_ref() == Some(last) {
                Some(first)
            } else {
                None
            };
            if let Some(t) = target {
                ev.prevent_default();
                let _ = t.focus();
            }
        }
        // A field that handles Enter itself (a search box) has already taken it.
        "Enter"
            if !ev.shift_key() && !ev.ctrl_key() && !ev.alt_key() && !ev.default_prevented() =>
        {
            let in_line = ev
                .target()
                .and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
                .is_some_and(|i| {
                    !matches!(i.type_().as_str(), "button" | "checkbox" | "radio" | "file")
                });
            if !in_line {
                return;
            }
            ev.prevent_default();
            if let Some(b) = root
                .query_selector("footer .btn.primary:not([disabled])")
                .ok()
                .flatten()
                .and_then(|b| b.dyn_into::<web_sys::HtmlElement>().ok())
            {
                b.click();
            }
        }
        _ => {}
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
    let node = NodeRef::<leptos::html::Div>::new();
    // On the next frame: when the node loads it is not in the page yet, and focus() on it
    // does nothing, so Tab would walk the page behind the dialog first.
    node.on_load(|d| {
        request_animation_frame(move || {
            if let Some(f) = first_focus(&d) {
                let _ = f.focus();
            }
        });
    });
    // Focus goes back where it was when the dialog closes.
    let before = StoredValue::new_local(active_element());
    on_cleanup(move || {
        if let Some(Some(el)) = before.try_get_value() {
            let _ = el.focus();
        }
    });
    view! {
        <div class="modal"
            on:mousedown=move |ev| pressed_on_backdrop.set_value(ev.target() == ev.current_target())
            on:click=move |ev| {
                if ev.target() == ev.current_target() && pressed_on_backdrop.get_value() { close() }
            }
            on:keydown=move |ev| dialog_keys(ev, node.get_untracked().map(Into::into))>
            <div class="dialog" class:wide=wide role="dialog" aria-modal="true" aria-label=label node_ref=node>
                <header><h2>{title}</h2><button class="btn ghost" type="button" aria-label="Close" title="Close (Esc)" on:click=|_| close()>"✕"</button></header>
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

/// What the New package dialog makes of the installer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Making {
    Package,
    /// A new version of an application the company already has.
    Version,
    /// The installer read into a package of the same version: the one open, or the
    /// company's.
    Import,
    /// The installer added to the company's package of the same version as a variant.
    Variant,
    /// The installer added to the open package as a prerequisite: a runtime it needs.
    Prerequisite,
}

/// The three choices of Install for, as the dialog offers them.
const INSTALL_FOR: &[(&str, &str)] = &[
    ("system", "The computer (SYSTEM)"),
    ("every_user", "Every user (Active Setup)"),
    ("user", "The signed-in user"),
];

/// A package `winget_search` found.
#[derive(Clone, PartialEq, serde::Deserialize)]
struct WingetHit {
    name: String,
    id: String,
    version: String,
}

/// What a WinGet manifest says of the package, over what its installer says.
#[derive(Clone, PartialEq)]
struct WingetValues {
    id: String,
    publisher: String,
    name: String,
    version: String,
    arch: Option<Arch>,
}

#[derive(serde::Deserialize)]
struct WingetDownloaded {
    path: String,
    manifest: WingetManifest,
}

#[derive(serde::Deserialize)]
struct WingetManifest {
    id: String,
    version: String,
    name: String,
    publisher: String,
    architecture: Option<String>,
    installer_type: Option<String>,
    silent: Option<String>,
}

/// The installer types the packager can ask WinGet for; empty is MSI first, then what
/// winget picks.
const WINGET_TYPES: &[(&str, &str)] = &[
    ("", "Auto (MSI first)"),
    ("msi", "MSI"),
    ("wix", "MSI (WiX)"),
    ("msix", "MSIX"),
    ("exe", "EXE"),
    ("nullsoft", "EXE (NSIS)"),
    ("inno", "EXE (Inno Setup)"),
    ("burn", "EXE (WiX Burn)"),
];

/// Search WinGet, pick a package, version and installer type, and download it; `done`
/// gets the installer's path and the manifest's values.
fn winget_panel(
    arch: RwSignal<Arch>,
    done: impl Fn(String, WingetValues) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let query = RwSignal::new(String::new());
    let hits = RwSignal::new(Vec::<WingetHit>::new());
    let picked = RwSignal::new(None::<WingetHit>);
    let versions = RwSignal::new(Vec::<String>::new());
    let version = RwSignal::new(String::new());
    let kind = RwSignal::new(String::new());
    let busy = RwSignal::new(None::<&'static str>);
    let note = RwSignal::new(None::<Result<String, String>>);
    let search = move || {
        let q = query.get_untracked();
        if q.trim().is_empty() {
            return;
        }
        busy.set(Some("Searching…"));
        note.set(None);
        picked.set(None);
        spawn_local(async move {
            match api::call::<Vec<WingetHit>>("winget_search", json!({ "query": q })).await {
                Ok(list) => {
                    if list.is_empty() {
                        note.set(Some(Err(format!("Nothing in WinGet matches {q}."))));
                    }
                    hits.set(list);
                }
                Err(e) => note.set(Some(Err(e))),
            }
            busy.set(None);
        });
    };
    let pick = move |h: WingetHit| {
        let id = h.id.clone();
        versions.set(vec![h.version.clone()]);
        version.set(h.version.clone());
        picked.set(Some(h));
        spawn_local(async move {
            if let Ok(list) = api::call::<Vec<String>>("winget_versions", json!({ "id": id })).await
                && !list.is_empty()
                && picked.with_untracked(|p| p.as_ref().is_some_and(|p| p.id == id))
            {
                versions.set(list);
            }
        });
    };
    let download = move |_| {
        let Some(h) = picked.get_untracked() else {
            return;
        };
        busy.set(Some("Downloading…"));
        note.set(None);
        let t = kind.get_untracked();
        let req = json!({
            "id": h.id,
            "version": version.get_untracked(),
            "arch": arch.get_untracked(),
            "installer_type": (!t.is_empty()).then_some(t),
        });
        spawn_local(async move {
            match api::call::<WingetDownloaded>("winget_download", req).await {
                Ok(d) => {
                    let m = d.manifest;
                    note.set(Some(Ok(format!(
                        "Downloaded {} {} ({}{}); its SHA-256 matched the manifest.",
                        m.name,
                        m.version,
                        m.installer_type.as_deref().unwrap_or("installer"),
                        m.silent
                            .as_deref()
                            .map(|s| format!(", silent {s}"))
                            .unwrap_or_default()
                    ))));
                    let arch = match m.architecture.as_deref() {
                        Some("x64") => Some(Arch::X64),
                        Some("x86") => Some(Arch::X86),
                        Some("arm64") => Some(Arch::Arm64),
                        _ => None,
                    };
                    done(
                        d.path,
                        WingetValues {
                            id: m.id,
                            publisher: m.publisher,
                            name: m.name,
                            version: m.version,
                            arch,
                        },
                    );
                }
                Err(e) => note.set(Some(Err(e))),
            }
            busy.set(None);
        });
    };
    view! {
        <div class="delivery-item" style="margin-top:8px">
            <div class="row-actions">
                <input type="search" class="wg-search" aria-label="Search WinGet" placeholder="Search WinGet, such as 7-Zip or Notepad++"
                    prop:value=move || query.get()
                    on:input=move |ev| query.set(event_target_value(&ev))
                    on:keydown=move |ev| if ev.key() == "Enter" { ev.prevent_default(); ev.stop_propagation(); search() } />
                <button class="btn" type="button" prop:disabled=move || busy.get().is_some()
                    on:click=move |_| search()>"Search"</button>
                <span class="hint">{move || busy.get()}</span>
            </div>
            // The hits as a table: a click anywhere on a row picks it; its name is the
            // button that Tab stops on, and Enter or Space there picks it too.
            {move || {
                let list = hits.get();
                (!list.is_empty()).then(|| {
                    let count = list.len();
                    view! {
                        <p class="hint wg-count">{format!("{count} found: pick one")}</p>
                        <div class="wg-hits">
                            <table class="list">
                                <thead><tr><th>"Name"</th><th>"WinGet ID"</th><th>"Latest"</th></tr></thead>
                                <tbody>
                                    {list.into_iter().map(|h| {
                                        let chosen = { let id = h.id.clone(); move || picked.with(|p| p.as_ref().is_some_and(|p| p.id == id)) };
                                        let (name, id, ver) = (h.name.clone(), h.id.clone(), h.version.clone());
                                        view! {
                                            <tr class:selected=chosen.clone() on:click=move |_| pick(h.clone())>
                                                <td><button class="wg-name" type="button" aria-pressed={ let chosen = chosen.clone(); move || chosen().to_string() }>{name}</button></td>
                                                <td class="mono">{id}</td>
                                                <td class="mono">{ver}</td>
                                            </tr>
                                        }
                                    }).collect_view()}
                                </tbody>
                            </table>
                        </div>
                    }
                })
            }}
            {move || picked.get().map(|h| view! {
                <div class="row-actions" style="margin-top:8px">
                    <b>{h.name.clone()}</b>
                    <label>"Version"</label>
                    <select aria-label="WinGet version" prop:value=move || version.get()
                        on:change=move |ev| version.set(event_target_value(&ev))>
                        {move || versions.get().into_iter().map(|v| view! { <option value=v.clone()>{v.clone()}</option> }).collect_view()}
                    </select>
                    <label>"Installer"</label>
                    <select aria-label="Installer type" prop:value=move || kind.get()
                        on:change=move |ev| kind.set(event_target_value(&ev))>
                        {WINGET_TYPES.iter().map(|(v, l)| view! { <option value=*v>{*l}</option> }).collect_view()}
                    </select>
                    <button class="btn primary" type="button" prop:disabled=move || busy.get().is_some()
                        on:click=download>"Download"</button>
                </div>
            })}
            {move || note.get().map(|r| match r {
                Ok(t) => view! { <p class="hint">{t}</p> }.into_any(),
                Err(e) => view! { <p class="err-text" role="alert">{e}</p> }.into_any(),
            })}
            <p class="hint">"winget downloads the installer and checks its SHA-256 against the manifest. An MSI is taken over an EXE unless you pick a type. The manifest's publisher, name, version and silent switches go into the package."</p>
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
    // The language: the company's default, else the packager's, else EN.
    let personal = c.settings().map(|s| s.package_defaults);
    let personal_lang = personal.as_ref().and_then(|d| default_text(d, "lang"));
    let (vendor, name, version, lang) = (
        RwSignal::new(start_vendor.unwrap_or_default()),
        RwSignal::new(String::new()),
        RwSignal::new(String::new()),
        RwSignal::new(personal_lang.unwrap_or_else(|| "EN".to_string())),
    );
    let arch = RwSignal::new(Arch::X64);
    let template = RwSignal::new(String::new());
    let templates = RwSignal::new(Vec::<String>::new());
    let templates_problem = RwSignal::new(None::<String>);
    let default_template = RwSignal::new(None::<String>);
    // Install for: the installer's guess, else the company's default, else the packager's,
    // else the computer.
    let personal_for = personal
        .as_ref()
        .and_then(|d| default_text(d, "install_as"));
    let install_for = RwSignal::new(personal_for.unwrap_or_else(|| "system".to_string()));
    let for_note = RwSignal::new(None::<String>);
    let making = RwSignal::new(Making::Package);
    // Once the packager picks what to make, the dialog no longer picks it.
    let picked = RwSignal::new(false);
    let root = StoredValue::new(
        c.index
            .with_untracked(|i| i.as_ref().map(|i| i.root.clone()).unwrap_or_default()),
    );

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
                let defaults = v.config.get("package_defaults");
                if let Some(l) = defaults.and_then(|d| default_text(d, "lang")) {
                    lang.set(l);
                }
                if let Some(who) = defaults.and_then(|d| default_text(d, "install_as"))
                    && for_note.get_untracked().is_none()
                {
                    install_for.set(who);
                }
                templates.set(v.templates);
                templates_problem.set(v.templates_problem);
            }
        });
    }

    // An installer winget downloaded: its path and the manifest's publisher, name, version
    // and architecture, which win over what the file itself says.
    let from_winget = RwSignal::new(None::<(String, WingetValues)>);
    let read = move |path: String| {
        reading.set(true);
        error.set(None);
        spawn_local(async move {
            match api::call::<InspectView>("inspect", json!({ "path": path })).await {
                Ok(mut v) => {
                    if let Some((p, w)) = from_winget.get_untracked()
                        && p == path
                    {
                        v.vendor = w.publisher.clone();
                        v.name = w.name.clone();
                        v.version = w.version.clone();
                        if let Some(a) = w.arch {
                            v.arch = a;
                        }
                        for f in ["app.vendor", "app.name", "app.version"] {
                            v.provenance
                                .insert(f.into(), format!("WinGet manifest {}", w.id));
                        }
                    }
                    vendor.set(v.vendor.clone());
                    name.set(v.name.clone());
                    version.set(v.version.clone());
                    // The installer does not say which language it is; the default stays.
                    if v.provenance.contains_key("app.lang") {
                        lang.set(v.lang.clone());
                    }
                    // An installer that only installs per user.
                    match v.provenance.get("deployment.install_as") {
                        Some(from) => {
                            install_for.set("user".into());
                            for_note.set(Some(format!("from {from}")));
                        }
                        None => for_note.set(None),
                    }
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
                from_winget.set(None);
                installer.set(Some(p.clone()));
                read(p);
            }
        });
    };
    let winget_open = RwSignal::new(false);
    let winget = winget_panel(arch, move |path, values| {
        from_winget.set(Some((path.clone(), values)));
        winget_open.set(false);
        installer.set(Some(path.clone()));
        read(path);
    });

    // The newest version of the application, when the company has it already.
    let existing = Memo::new(move |_| {
        let (v, n) = (vendor.get(), name.get());
        let (v, n) = (v.trim(), n.trim());
        if v.is_empty() || n.is_empty() {
            return None;
        }
        c.index.with(|i| {
            i.iter()
                .flat_map(|i| i.entries.iter())
                .filter(|e| e.vendor.eq_ignore_ascii_case(v) && e.app.eq_ignore_ascii_case(n))
                .max_by(|a, b| crate::start::natural(&a.version, &b.version))
                .cloned()
        })
    });
    // The company's package of this very version, when it has one already.
    let same = Memo::new(move |_| {
        let (v, n, ver) = (vendor.get(), name.get(), version.get());
        let (v, n, ver) = (v.trim(), n.trim(), ver.trim());
        if v.is_empty() || n.is_empty() || ver.is_empty() {
            return None;
        }
        c.index.with(|i| {
            i.iter()
                .flat_map(|i| i.entries.iter())
                .find(|e| {
                    e.vendor.eq_ignore_ascii_case(v)
                        && e.app.eq_ignore_ascii_case(n)
                        && e.version.eq_ignore_ascii_case(ver)
                })
                .cloned()
        })
    });
    // Its project folder and the architectures it installs for, once read.
    let same_pkg = RwSignal::new(None::<(String, Vec<String>)>);
    Effect::new(move |_| {
        same_pkg.set(None);
        let Some(e) = same.get() else { return };
        spawn_local(async move {
            if let Ok(p) = api::call::<PackageView>(
                "package",
                json!({ "vendor": e.vendor, "app": e.app, "version": e.version }),
            )
            .await
                && same.try_get_untracked().flatten().as_ref() == Some(&e)
            {
                same_pkg.try_set(Some((p.project_dir, p.archs)));
            }
        });
    });
    // The package open, when it can take the installer.
    let open = move || {
        c.open.with(|o| {
            o.as_ref()
                .filter(|o| !o.read_only)
                .map(|o| (o.project_dir.clone(), o.project.app.clone()))
        })
    };
    let can_import = move || installer.with(Option::is_some) && open().is_some();
    // The dialog's pick, until the packager makes one: the company's package of this
    // version (as a variant when it is for another architecture), the version open when it
    // is this one, a new version when the company has the application, else a new package.
    Effect::new(move |_| {
        let found = existing.get();
        let this = same.get().is_some() && installer.with(Option::is_some);
        let other_arch = same_pkg.with(|s| {
            s.as_ref()
                .is_some_and(|(_, archs)| !archs.iter().any(|a| *a == tag(&arch.get())))
        });
        let same_as_open = open().is_some_and(|(_, app)| {
            app.vendor.eq_ignore_ascii_case(vendor.get().trim())
                && app.name.eq_ignore_ascii_case(name.get().trim())
                && app.version.eq_ignore_ascii_case(version.get().trim())
        });
        if picked.get_untracked() {
            return;
        }
        making.set(if this && other_arch {
            Making::Variant
        } else if this || (same_as_open && can_import()) {
            Making::Import
        } else if found.is_some() {
            Making::Version
        } else {
            Making::Package
        });
    });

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
            "{}\\\n└── {}\\\n    └── {}\\\n        └── {}\\\n            ├── Documentation\\\n            ├── Project\\\n            └── Release\\",
            root.get_value(),
            // An empty field shows its name, not a folder without one.
            or_label(vendor.get(), "Vendor"),
            or_label(name.get(), "Application"),
            or_label(version.get(), "Version")
        )
    };

    let create_package = move || {
        let who = install_for.get_untracked();
        let req = NewReq {
            installer: installer.get_untracked(),
            vendor: vendor.get_untracked(),
            name: name.get_untracked(),
            version: version.get_untracked(),
            arch: arch.get_untracked(),
            lang: lang.get_untracked(),
            template: Some(template.get_untracked()).filter(|t| !t.is_empty()),
            install_as: Some(if who == "user" {
                InstallAs::User
            } else {
                InstallAs::System
            }),
        };
        spawn_local(async move {
            match api::call::<NewPackage>("new_package", json!({ "req": req })).await {
                Ok(p) => {
                    c.modal.set(Modal::None);
                    if !p.notes.is_empty() {
                        c.say(p.notes.join(" "));
                    }
                    c.log(format!("Created {} {} {}", p.vendor, p.app, p.version));
                    c.check_index();
                    c.selected
                        .set(Some((p.vendor.clone(), p.app.clone(), p.version.clone())));
                    c.open_package_then(p.project_dir, "normal", None, move |c| {
                        if who == "every_user" {
                            crate::steps::apply_every_user(c);
                        }
                    });
                }
                Err(e) => error.set(Some(e)),
            }
            busy.set(false);
        });
    };
    let create_version = move || {
        let Some(from) = existing.get_untracked() else {
            busy.set(false);
            return;
        };
        let (next, file) = (version.get_untracked(), installer.get_untracked());
        spawn_local(async move {
            let made = async {
                let p = api::call::<PackageView>(
                    "package",
                    json!({ "vendor": from.vendor, "app": from.app, "version": from.version }),
                )
                .await?;
                api::call::<(String, Vec<String>)>(
                    "new_version",
                    json!({ "project_dir": p.project_dir, "version": next, "installer": file }),
                )
                .await
            };
            match made.await {
                Ok((dir, notes)) => {
                    c.modal.set(Modal::None);
                    c.note(format!(
                        "New version {next} of {} {}: {}",
                        from.vendor,
                        from.app,
                        notes.join("; ")
                    ));
                    c.check_index();
                    c.open_package(dir, "normal");
                }
                Err(e) => error.set(Some(e)),
            }
            busy.set(false);
        });
    };
    // The package an import goes into: the company's of this version, else the one open.
    let target = move || match same.get() {
        Some(e) => Some((
            same_pkg.with(|s| s.as_ref().map(|(d, _)| d.clone())),
            format!("{} {} {}", e.vendor, e.app, e.version),
        )),
        None => open().filter(|_| can_import()).map(|(d, app)| {
            (
                Some(d),
                format!("{} {} {}", app.vendor, app.name, app.version),
            )
        }),
    };
    let import = move |command: &'static str, how: &'static str| {
        let (Some((dir, label)), Some(file)) = (untrack(target), installer.get_untracked()) else {
            busy.set(false);
            return;
        };
        let Some(dir) = dir else {
            error.set(Some(format!("{label} is still being read; try again")));
            busy.set(false);
            return;
        };
        let run = move |c: crate::state::Ctx| {
            spawn_local(async move {
                // What is waiting goes first: the import rewrites the project file.
                if !c.saved().await {
                    busy.try_set(false);
                    return;
                }
                let dir = c.project_dir().unwrap_or_default();
                match api::call::<Vec<String>>(
                    command,
                    json!({ "project_dir": dir, "installer": file.clone() }),
                )
                .await
                {
                    Ok(changes) => {
                        c.modal.set(Modal::None);
                        c.note(format!(
                            "Imported {} into {label}{how}: {}",
                            crate::steps::file_name(&file),
                            changes.join("; ")
                        ));
                        c.check_index();
                        c.view.set(View::Editor);
                        c.reload();
                    }
                    Err(e) => {
                        error.try_set(Some(e));
                    }
                }
                busy.try_set(false);
            });
        };
        // The package is opened first when it is not the one open.
        let is_open = !c.read_only()
            && c.project_dir()
                .is_some_and(|d| d.eq_ignore_ascii_case(&dir));
        if is_open {
            run(c);
        } else {
            c.open_package_then(dir, "normal", None, run);
        }
    };
    // What cannot be made: a package or version that exists already.
    let conflict = move || {
        match making.get() {
        Making::Package | Making::Version => same.get().map(|e| {
            let what = format!("{} {} {}", e.vendor, e.app, e.version);
            if installer.with(Option::is_some) {
                format!("{what} exists already: import the installer into it, or choose another version.")
            } else {
                format!("{what} exists already: choose another version.")
            }
        }),
        Making::Import | Making::Variant | Making::Prerequisite => None,
    }
    };
    let create = move |_| {
        busy.set(true);
        error.set(None);
        match making.get_untracked() {
            Making::Package => create_package(),
            Making::Version => create_version(),
            Making::Import => import("import_installer", ""),
            Making::Variant => import("import_variant", " as a variant"),
            Making::Prerequisite => import("add_prerequisite", " as a prerequisite"),
        }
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
                let kind = if v.info.kind == "msi" { "Windows Installer".to_string() } else if v.info.kind == "msix" { "MSIX".to_string() } else {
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
            None => view! { <div><div class="file">"No installer"</div><div class="hint">"Drop an MSI, MSIX or EXE on the window, or choose one. You can also start empty."</div></div> }.into_any(),
        }
    };
    let notes = move || {
        info.with(|i| {
            i.as_ref().map(|i| {
                let mut all = i.info.notes.clone();
                if !i.missing.is_empty() {
                    // The fields by their labels here, not their keys in adtwrap.toml.
                    let fields: Vec<&str> = i
                        .missing
                        .iter()
                        .map(|m| match m.as_str() {
                            "app.vendor" => "Vendor",
                            "app.name" => "Application",
                            "app.version" => "Version",
                            "app.arch" => "Architecture",
                            "app.lang" => "Language",
                            other => other,
                        })
                        .collect();
                    all.push(format!(
                        "Not in the installer, fill in: {}",
                        fields.join(", ")
                    ));
                }
                all.into_iter()
                    .map(|n| view! { <li>{n}</li> })
                    .collect_view()
            })
        })
    };
    // What to make: only asked when there is more than a new package to choose from.
    let choice = move || {
        let found = existing.get();
        let into = target().filter(|_| installer.with(Option::is_some));
        let variant = same.get().is_some() && into.is_some();
        // A new version only for a version the company does not have.
        let found = found.filter(|_| same.get().is_none() || making.get() == Making::Version);
        (found.is_some() || into.is_some()).then(|| {
            let pick = move |m: Making| {
                move |_| {
                    picked.set(true);
                    making.set(m);
                }
            };
            let pressed = move |m: Making| move || (making.get() == m).to_string();
            view! {
                <div class="field" style="margin-top:14px">
                    <label>"Make"</label>
                    <div class="seg" role="group" aria-label="Make">
                        <button type="button" aria-pressed=pressed(Making::Package) on:click=pick(Making::Package)>"A new package"</button>
                        {found.map(|e| view! {
                            <button type="button" aria-pressed=pressed(Making::Version) on:click=pick(Making::Version)>
                                {format!("A new version of {} (from {})", e.app, e.version)}</button>
                        })}
                        {into.clone().map(|(_, label)| view! {
                            <button type="button" aria-pressed=pressed(Making::Import) on:click=pick(Making::Import)>
                                {format!("Import into {label}")}</button>
                        })}
                        {into.clone().filter(|_| variant).map(|(_, label)| view! {
                            <button type="button" aria-pressed=pressed(Making::Variant) on:click=pick(Making::Variant)>
                                {format!("Add to {label} as a variant")}</button>
                        })}
                        {into.map(|(_, label)| view! {
                            <button type="button" aria-pressed=pressed(Making::Prerequisite) on:click=pick(Making::Prerequisite)
                                title="A runtime the app needs, such as Visual C++ or .NET: installed before the steps where it is missing">
                                {format!("Add to {label} as a prerequisite")}</button>
                        })}
                    </div>
                </div>
            }
        })
    };
    let for_hint = move || match install_for.get().as_str() {
        "every_user" => {
            "Installs as SYSTEM and runs the installer once for each user at logon, through Active Setup; its install step is turned off."
        }
        "user" => {
            "Runs as the signed-in user, without administrator rights. Per user does not apply."
        }
        _ => "Installs once for the whole computer, as SYSTEM.",
    };
    let fields = move || {
        match making.get() {
        Making::Package => view! {
            <div class="grid" style="margin-top:16px">
                {input("Vendor", vendor, Some(prov("app.vendor")))}
                {input("Application", name, Some(prov("app.name")))}
                {input("Version", version, Some(prov("app.version")))}
                <div class="field"><label>"Architecture"</label>
                    <select aria-label="Architecture" on:change=move |ev| { if let Some(a) = untag::<Arch>(&event_target_value(&ev)) { arch.set(a) } }>
                        {["x64", "x86", "arm64"].into_iter().map(|a| view! { <option value=a selected=move || tag(&arch.get()) == a>{a}</option> }).collect_view()}
                    </select>
                    {move || prov("app.arch").get().map(|n| view! { <span class="from-note">{n}</span> })}
                </div>
                {input("Language", lang, None)}
                <div class="field"><label>"Template"</label>
                    <select aria-label="Template" on:change=move |ev| template.set(event_target_value(&ev))>
                        // "builtin" is the toolkit's own settings: named as the Templates tab names it.
                        <option value="" selected=true>{move || match default_template.get().filter(|t| t != "builtin") {
                            Some(t) => format!("{t} (company default)"),
                            None => "Company default (none)".to_string(),
                        }}</option>
                        <option value="builtin">"None (the toolkit's own)"</option>
                        {move || templates.get().into_iter().map(|t| { let v = t.clone(); view! { <option value=v>{t}</option> } }).collect_view()}
                    </select>
                    // The company's templates could not be listed (its share is away).
                    {move || templates_problem.get().map(|p| view! { <span class="field-error" role="alert">{format!("The templates cannot be read: {p}")}</span> })}
                </div>
                <div class="field wide"><label>"Install for"</label>
                    <select aria-label="Install for" class:from=move || for_note.get().is_some()
                        on:change=move |ev| install_for.set(event_target_value(&ev))>
                        {INSTALL_FOR.iter().map(|(v, l)| view! { <option value=*v selected=move || install_for.get() == *v>{*l}</option> }).collect_view()}
                    </select>
                    {move || for_note.get().map(|n| view! { <span class="from-note">{format!("The signed-in user {n}: the installer only installs per user")}</span> })}
                    <span class="inherit">{for_hint}</span>
                </div>
            </div>
            <div class="dest">{move || dest()}</div>
        }.into_any(),
        Making::Version => {
            let from = existing.get_untracked().map(|e| format!("{} {} {}", e.vendor, e.app, e.version)).unwrap_or_default();
            view! {
                <p class="hint" style="margin:14px 0 0">{format!("Copies the project of {from} with its notes and changelog; the steps stay and point at this installer.")}</p>
                <div class="grid mt-12">
                    {input("New version", version, Some(prov("app.version")))}
                </div>
            }.into_any()
        }
        Making::Import => view! {
            <p class="hint" style="margin:14px 0 0">"Copies the installer into the package's Files folder, records it under Source and fills in the steps, detection and processes to close the package does not have yet. Steps you wrote stay."</p>
        }.into_any(),
        Making::Variant => view! {
            <p class="hint" style="margin:14px 0 0">"Copies the installer into the package's Files folder and adds its install, uninstall and repair steps and its detection for this variant only. The installer already there becomes a variant too."</p>
        }.into_any(),
        Making::Prerequisite => view! {
            <p class="hint" style="margin:14px 0 0">"Copies the installer into Files\\Prereqs and adds it under Actions › Prerequisites: installed before the steps wherever its detection rules do not find it, and never removed. It must be an offline installer. For Visual C++, .NET and WebView2 the arguments and rules are filled in."</p>
        }.into_any(),
    }
    };
    let action = move || match making.get() {
        Making::Package => "Create package",
        Making::Version => "Create version",
        Making::Import => "Import",
        Making::Variant => "Add variant",
        Making::Prerequisite => "Add prerequisite",
    };

    let body = view! {
        <div class="drop">
            {file}
            <span class="spacer"></span>
            // One above the other, the file first.
            <div style="display:flex;flex-direction:column;align-items:stretch;gap:8px">
                <button class="btn" type="button" on:click=choose>"Choose installer…"</button>
                <button class="btn" type="button" title="Search WinGet and download an installer, its SHA-256 checked"
                    on:click=move |_| winget_open.update(|o| *o = !*o)>"From WinGet…"</button>
            </div>
        </div>
        <div hidden=move || !winget_open.get()>{winget}</div>
        <ul class="hint" style="margin:8px 0 0">{notes}</ul>
        {choice}
        {fields}
        {move || conflict().map(|e| view! { <p class="err-text" role="alert">{e}</p> })}
        {move || error.get().map(|e| view! { <p class="err-text">{e}</p> })}
    };
    let footer = view! {
        <span class="hint">{move || match making.get() {
            Making::Package if installer.with(Option::is_none) => "The package starts without steps; import an installer later under Source.",
            Making::Package => "Install and uninstall steps, processes to close and a detection rule are filled in from the installer.",
            Making::Version => "The new version opens when it is created.",
            Making::Import | Making::Variant | Making::Prerequisite => "Undo (Ctrl+Z) takes the changes to the project back; the file stays in Files.",
        }}</span>
        <button class="btn" type="button" on:click=|_| close()>"Cancel"</button>
        <button class="btn primary" type="button" prop:disabled=move || busy.get() || reading.get() || conflict().is_some() on:click=create>{action}</button>
    };
    dialog("New package".into(), false, body, footer)
}

/// `text`, or `<label>` while it is empty.
fn or_label(text: String, label: &str) -> String {
    if text.trim().is_empty() {
        format!("<{label}>")
    } else {
        text
    }
}

/// A text default (`lang`, `author`) from a `package_defaults` table; `None` when unset.
fn default_text(defaults: &Value, key: &str) -> Option<String> {
    defaults
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

fn new_version(project_dir: String, from: String) -> impl IntoView {
    let c = ctx();
    // "7-Zip 24.09": the application is the folder above the version's, as the company
    // lays packages out (Vendor\App\Version\Project).
    let from = project_dir
        .trim_end_matches('\\')
        .rsplit('\\')
        .skip_while(|part| part.eq_ignore_ascii_case("Project"))
        .nth(1)
        .filter(|app| !app.is_empty())
        .map_or_else(|| from.clone(), |app| format!("{app} {from}"));
    let version = RwSignal::new(String::new());
    let installer = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let choose = move |_| {
        spawn_local(async move {
            if let Ok(Some(p)) =
                api::call::<Option<String>>("pick_file", json!({ "kind": "installer" })).await
            {
                error.set(None);
                match api::call::<InspectView>("inspect", json!({ "path": p.clone() })).await {
                    Ok(v) if version.get_untracked().is_empty() => version.set(v.version),
                    Ok(_) => {}
                    // The installer can still be used; only its version is not known.
                    Err(e) => error.set(Some(format!(
                        "The installer could not be read, so its version is not filled in: {e}"
                    ))),
                }
                installer.set(Some(p));
            }
        });
    };
    let dir = StoredValue::new(project_dir);
    let from_note = StoredValue::new(from.clone());
    let create = move |_| {
        busy.set(true);
        error.set(None);
        // Taken now: the dialog and its signals are gone once the version is made.
        let (next_version, from_note) = (version.get_untracked(), from_note.get_value());
        spawn_local(async move {
            match api::call::<(String, Vec<String>)>(
                "new_version",
                json!({ "project_dir": dir.get_value(), "version": version.get_untracked(), "installer": installer.get_untracked() }),
            )
            .await
            {
                Ok((next, notes)) => {
                    c.modal.set(Modal::None);
                    // Kept in Activity too: the notes say what still points at the old version.
                    c.note(format!(
                        "New version {} from {from_note}: {}",
                        next_version.trim(),
                        notes.join("; ")
                    ));
                    c.check_index();
                    c.open_package(next, "normal");
                }
                Err(e) => error.set(Some(e)),
            }
            busy.set(false);
        });
    };
    let body = view! {
        <p class="hint gap-below-12">{format!("Copies the project of {from} with its notes and changelog. The steps stay; installer media are not copied.")}</p>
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
        <span class="hint">{move || (!busy.get() && version.get().trim().is_empty()).then_some("Enter the new version to go on.")}</span>
        <button class="btn" type="button" on:click=|_| close()>"Cancel"</button>
        <button class="btn primary" type="button" prop:disabled=move || busy.get() || version.get().trim().is_empty() on:click=create>"Create version"</button>
    };
    dialog("New version".into(), false, body, footer)
}

fn create_company() -> impl IntoView {
    let c = ctx();
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let (n, root) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let browse = move |_| {
        spawn_local(async move {
            if let Ok(Some(p)) = api::call::<Option<String>>("pick_folder", api::None {}).await {
                root.set(p);
            }
        });
    };
    let create = move |_| {
        busy.set(true);
        error.set(None);
        let name = n.get_untracked().trim().to_string();
        spawn_local(async move {
            match api::call::<Settings>(
                "company_create",
                json!({ "name": name.clone(), "root": root.get_untracked() }),
            )
            .await
            {
                Ok(s) => {
                    c.modal.set(Modal::None);
                    c.companies_added(s, vec![name]);
                }
                Err(e) => {
                    error.try_set(Some(e));
                }
            }
            busy.try_set(false);
        });
    };
    let body = view! {
        <p class="hint gap-below-12">"Sets up a new company folder: adtwrap keeps the company's settings and templates in "<span class="mono">".adtwrap"</span>" inside it, so they travel with the folder, and creates the folder if it does not exist. To work with a company a colleague set up, use Find companies in a folder."</p>
        <div class="grid">
            {input("Name", n, None)}
            <div class="field wide"><label for="create-company-root">"Folder"</label>
                <div class="inline-row">
                    <input type="text" id="create-company-root" class="mono grow" placeholder="\\\\server\\Packaging\\Contoso"
                        prop:value=root on:input=move |ev| root.set(event_target_value(&ev)) />
                    <button class="btn" type="button" on:click=browse>"Browse…"</button>
                </div></div>
        </div>
        {move || error.get().map(|e| view! { <p class="err-text gap-above" role="alert">{e}</p> })}
    };
    let footer = view! {
        <span class="hint"></span>
        <button class="btn" type="button" on:click=|_| close()>"Cancel"</button>
        <button class="btn primary" type="button" prop:disabled=move || busy.get() on:click=create>
            {move || if busy.get() { "Creating…" } else { "Create company" }}</button>
    };
    dialog("Create a new company".into(), false, body, footer)
}

/// The company folders in a shared folder, to add: the way a packager new to a team gets
/// the companies to work with, each with its settings and templates.
fn find_companies(start: Option<String>) -> impl IntoView {
    let c = ctx();
    // The folder last looked in, else the one asked for.
    let first_root = c
        .settings()
        .and_then(|s| s.company_roots.first().cloned())
        .unwrap_or_default();
    let folder = RwSignal::new(start.clone().unwrap_or(first_root));
    // What was found, and in which folder; None before the first look.
    let found = RwSignal::new(None::<(String, Vec<FoundCompany>)>);
    let ticked = RwSignal::new(Vec::<String>::new());
    let error = RwSignal::new(None::<String>);
    let finding = RwSignal::new(false);
    let adding = RwSignal::new(false);
    // A newer look makes the answer of an older one stale.
    let looks = StoredValue::new(0u32);
    let find = move || {
        let root = folder.get_untracked().trim().to_string();
        if root.is_empty() {
            error.set(Some("Choose the folder the company folders are in".into()));
            return;
        }
        let n = looks.get_value() + 1;
        looks.set_value(n);
        finding.set(true);
        error.set(None);
        spawn_local(async move {
            let r = api::call::<Vec<FoundCompany>>(
                "companies_discover",
                json!({ "root": root.clone() }),
            )
            .await;
            if looks.try_get_value() != Some(n) {
                return;
            }
            match r {
                Ok(list) => {
                    // New ones are ticked; added ones and ones that cannot be read cannot be.
                    ticked.try_set(
                        list.iter()
                            .filter(|f| f.added.is_none() && f.problem.is_none())
                            .map(|f| f.root_text.clone())
                            .collect(),
                    );
                    found.try_set(Some((root, list)));
                }
                Err(e) => {
                    found.try_set(None);
                    error.try_set(Some(format!("The folder cannot be read: {e}")));
                }
            }
            finding.try_set(false);
        });
    };
    if start.is_some() {
        find();
    }
    let browse = move |_| {
        spawn_local(async move {
            if let Ok(Some(p)) = api::call::<Option<String>>("pick_folder", api::None {}).await {
                folder.try_set(p);
                find();
            }
        });
    };
    let add = move |_| {
        let Some((from, list)) = found.get_untracked() else {
            return;
        };
        let picked = ticked.get_untracked();
        let roots: Vec<String> = list
            .iter()
            .filter(|f| picked.contains(&f.root_text))
            .map(|f| f.root_text.clone())
            .collect();
        let names: Vec<String> = list
            .iter()
            .filter(|f| picked.contains(&f.root_text))
            .map(|f| f.name.clone())
            .collect();
        if roots.is_empty() {
            return;
        }
        adding.set(true);
        error.set(None);
        spawn_local(async move {
            match api::call::<Settings>("companies_join", json!({ "roots": roots, "from": from }))
                .await
            {
                Ok(s) => {
                    c.modal.set(Modal::None);
                    c.companies_added(s, names);
                }
                Err(e) => {
                    error.try_set(Some(e));
                }
            }
            adding.try_set(false);
        });
    };
    let row = move |f: FoundCompany| {
        let key = f.root_text.clone();
        let (k1, k2) = (key.clone(), key.clone());
        let can = f.added.is_none() && f.problem.is_none();
        let state = match (&f.added, &f.problem) {
            (Some(as_name), _) if *as_name == f.name => {
                view! { <span class="badge">"added"</span> }.into_any()
            }
            (Some(as_name), _) => {
                view! { <span class="badge">{format!("added as {as_name}")}</span> }.into_any()
            }
            (None, Some(_)) => view! { <span class="badge err">"cannot be read"</span> }.into_any(),
            (None, None) => ().into_any(),
        };
        let read_only = (can && !f.writable).then(|| {
            let tip = format!(
                "You do not have write access to {}\\.adtwrap: its settings and templates are read-only for you. Packages work as usual.",
                f.root_text
            );
            view! { <span class="badge warn" title=tip.clone() aria-label=tip>"read-only"</span> }
        });
        let templates = match f.templates {
            1 => "1 template".to_string(),
            n => format!("{n} templates"),
        };
        view! {
            <li class="found" class:off=!can>
                <label class="toggle">
                    <input type="checkbox" prop:disabled=!can
                        prop:checked=move || ticked.with(|t| t.contains(&k1))
                        on:change=move |ev| {
                            let on = event_target_checked(&ev);
                            let k = k2.clone();
                            ticked.update(|t| {
                                t.retain(|x| *x != k);
                                if on {
                                    t.push(k);
                                }
                            });
                        } />
                    <span><b>{f.name.clone()}</b>" "{state}{read_only}
                        <small class="mono">{f.root_text.clone()}</small>
                        {can.then(|| view! { <small>{templates}</small> })}
                        {f.problem.clone().map(|p| view! { <small class="err-text">{p}</small> })}
                    </span>
                </label>
            </li>
        }
    };
    let results = move || {
        found.get().map(|(root, list)| {
            if list.is_empty() {
                view! { <p class="note gap-above">{format!("No company folders in {root}; a company folder has a .adtwrap folder.")}</p> }.into_any()
            } else {
                view! { <ul class="found-list">{list.into_iter().map(row).collect_view()}</ul> }.into_any()
            }
        })
    };
    let count = move || {
        found.with(|f| {
            f.as_ref().map_or(0, |(_, list)| {
                ticked.with(|t| list.iter().filter(|x| t.contains(&x.root_text)).count())
            })
        })
    };
    let body = view! {
        <p class="hint gap-below-12">"A team keeps its companies in one shared folder, such as \\\\server\\Packaging. Each company folder brings its settings and templates along; tick the ones to work with."</p>
        <div class="field wide"><label for="find-companies-folder">"Folder"</label>
            <div class="inline-row">
                <input type="text" id="find-companies-folder" class="mono grow" placeholder="\\\\server\\Packaging"
                    prop:value=folder on:input=move |ev| folder.set(event_target_value(&ev))
                    on:keydown=move |ev| {
                        // Enter looks in the folder; it does not add yet.
                        if ev.key() == "Enter" {
                            ev.prevent_default();
                            ev.stop_propagation();
                            find();
                        }
                    } />
                <button class="btn" type="button" on:click=browse>"Browse…"</button>
                <button class="btn" type="button" prop:disabled=finding on:click=move |_| find()>
                    {move || if finding.get() { "Finding…" } else { "Find" }}</button>
            </div>
        </div>
        {results}
        {move || error.get().map(|e| view! { <p class="err-text gap-above" role="alert">{e}</p> })}
    };
    let footer = view! {
        <span class="hint"></span>
        <button class="btn" type="button" on:click=|_| close()>"Cancel"</button>
        <button class="btn primary" type="button" prop:disabled=move || adding.get() || finding.get() || count() == 0 on:click=add>
            {move || match (adding.get(), count()) {
                (true, _) => "Adding…".to_string(),
                (false, 0) => "Add companies".to_string(),
                (false, 1) => "Add 1 company".to_string(),
                (false, n) => format!("Add {n} companies"),
            }}</button>
    };
    dialog("Find companies in a folder".into(), true, body, footer)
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
