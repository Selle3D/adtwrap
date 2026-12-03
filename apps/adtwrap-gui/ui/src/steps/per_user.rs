//! 7 Per user: what every user gets in their own profile — registry values under HKCU, files
//! in the profile folders, an installer that only installs per user. A package running as
//! SYSTEM cannot write these as the user, so Active Setup runs `PerUser-<key>.ps1` once for
//! each user at logon, as that user.

use adtwrap_types::{
    Action, InstallAs, ParamValue, PerUser, PerUserFile, PerUserInstaller, PerUserValue, Phase,
    ProfileFolder, Project, RegistryType,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::{diagnostics, head};
use crate::api;
use crate::dto::RegImport;
use crate::files;
use crate::state::{Ctx, Step, ctx};

// ---------------------------------------------------------------- the installer

/// A parameter of a step as text: an array joined by spaces.
fn param_text(v: &ParamValue) -> String {
    match v {
        ParamValue::Bool(b) => b.to_string(),
        ParamValue::Int(n) => n.to_string(),
        ParamValue::Float(f) => f.to_string(),
        ParamValue::String(s) => s.clone(),
        ParamValue::Array(a) => a.iter().map(param_text).collect::<Vec<_>>().join(" "),
    }
}

fn param(a: &Action, name: &str) -> Option<String> {
    a.params
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| param_text(v))
}

/// A step's `-FilePath` as a path relative to Files: quotes and a leading
/// `$adtSession.DirFiles\` (or `$($adtSession.DirFiles)\`, `$dirFiles\`) taken off.
fn relative_to_files(path: &str) -> String {
    let p = path.trim().trim_matches(['"', '\'']);
    let lower = p.to_ascii_lowercase();
    let rest = match lower.find("dirfiles") {
        Some(at) => p[at + "dirfiles".len()..].trim_start_matches([')', '\\', '/']),
        None => p,
    };
    rest.replace('/', "\\")
}

fn same_file(path: &str, file: &str) -> bool {
    let (path, file) = (relative_to_files(path), file.trim().replace('/', "\\"));
    path.eq_ignore_ascii_case(&file)
        || path
            .to_ascii_lowercase()
            .ends_with(&format!("\\{}", file.to_ascii_lowercase()))
}

/// The install step that runs the package's installer: the first one (`enabled` as given)
/// whose `-FilePath` is `file`, or without a file the first one with a `-FilePath`.
fn installer_step(p: &Project, file: Option<&str>, enabled: bool) -> Option<usize> {
    let mut steps = p
        .install
        .iter()
        .enumerate()
        .filter(|(_, a)| a.enabled == enabled && a.script.is_none())
        .filter_map(|(i, a)| param(a, "FilePath").map(|f| (i, f)));
    match file {
        Some(file) => steps.find(|(_, f)| same_file(f, file)).map(|(i, _)| i),
        None => steps.next().map(|(i, _)| i),
    }
}

/// Install for: Every user. The package installs as SYSTEM with administrator rights and,
/// when there is no per-user installer yet, the package's installer becomes one: its file
/// and arguments from `source.file` and the install step that ran it, which is turned off
/// so it does not also run as SYSTEM. Returns the keys of the fields it changed.
pub(super) fn every_user(p: &mut Project) -> Vec<String> {
    let mut keys = vec![
        "deployment.install_as".to_string(),
        "deployment.require_admin".to_string(),
    ];
    p.deployment.install_as = InstallAs::System;
    p.deployment.require_admin = true;
    if p.per_user.installer.is_none() {
        let source = p
            .source
            .as_ref()
            .map(|s| s.file.trim().to_string())
            .filter(|f| !f.is_empty());
        let step =
            installer_step(p, source.as_deref(), true).or_else(|| installer_step(p, None, true));
        let from_step = |name: &str| step.and_then(|i| param(&p.install[i], name));
        let file = source
            .or_else(|| from_step("FilePath").map(|f| relative_to_files(&f)))
            .unwrap_or_default();
        // An MSI started without arguments opens its full dialog at every user's logon:
        // msiexec gets /qn, as Start-ADTMsiProcess would have given it, and the step's
        // extra properties come along.
        let is_msi = file.to_ascii_lowercase().ends_with(".msi")
            || step.is_some_and(|i| {
                p.install[i]
                    .command
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case("Start-ADTMsiProcess"))
            });
        let arguments = match from_step("ArgumentList") {
            Some(a) => a,
            None if is_msi => {
                let extra = from_step("AdditionalArgumentList").unwrap_or_default();
                format!("/qn {extra}").trim().to_string()
            }
            None => String::new(),
        };
        p.per_user.installer = Some(PerUserInstaller {
            file,
            arguments,
            ..PerUserInstaller::default()
        });
        keys.push("per_user.installer".into());
        if let Some(i) = step {
            p.install[i].enabled = false;
            keys.push(format!("install[{i}].enabled"));
        }
    }
    keys
}

/// Takes the per-user installer away and turns the install step that runs the same file on
/// again: the reverse of [`every_user`]. Returns the keys it changed and the step, if one.
pub(super) fn installer_back(p: &mut Project) -> (Vec<String>, Option<usize>) {
    let Some(inst) = p.per_user.installer.take() else {
        return (Vec::new(), None);
    };
    let mut keys = vec!["per_user.installer".to_string()];
    let file = inst.file.trim();
    let step = (!file.is_empty())
        .then(|| installer_step(p, Some(file), false))
        .flatten();
    if let Some(i) = step {
        p.install[i].enabled = true;
        keys.push(format!("install[{i}].enabled"));
    }
    (keys, step)
}

fn who_label(who: InstallAs) -> &'static str {
    match who {
        InstallAs::System => "the computer (SYSTEM)",
        InstallAs::User => "the signed-in user",
    }
}

/// Install for: the computer or the signed-in user. A per-user installer goes back to its
/// install step; registry values and files stay, and validation says when they cannot work
/// (a package running as the user cannot register Active Setup). Leaving Every user is
/// asked first, as it moves the installer.
pub(super) fn install_for(c: Ctx, who: InstallAs) {
    if c.read_only() {
        c.say("The package is open read-only");
        return;
    }
    let Some(mut probe) = c.project.get_untracked() else {
        return;
    };
    let change = move |p: &mut Project| {
        p.deployment.install_as = who;
        // A user install runs without administrator rights.
        if who == InstallAs::User {
            p.deployment.require_admin = false;
        }
        installer_back(p)
    };
    let (moved, step) = change(&mut probe);
    let mut said = Vec::new();
    if !moved.is_empty() {
        said.push(match step {
            Some(i) => format!(
                "The installer no longer runs for each user at logon; install step {} runs it again, once.",
                i + 1
            ),
            None => "The installer no longer runs for each user at logon; add an install step that runs it.".into(),
        });
    }
    if who == InstallAs::User {
        said.push("The package runs without administrator rights.".into());
        if probe.per_user.is_active() {
            said.push(
                "The settings in Per user need a package that installs as SYSTEM; they are reported until they are removed or Install for changes back.".into(),
            );
        }
    }
    let text = said.join(" ");
    let leaves_every_user = !moved.is_empty();
    let apply = move || {
        let mut keys = vec![
            "deployment.install_as".to_string(),
            "deployment.require_admin".to_string(),
        ];
        keys.extend(moved.iter().cloned());
        let name = c.package_name();
        c.edit_keys(keys, |p| {
            change(p);
        });
        c.log(
            format!("{name}: Install for is {} now. {text}", who_label(who))
                .trim()
                .to_string(),
        );
    };
    if !leaves_every_user {
        apply();
    } else {
        c.confirm(
            format!("Install for {}", who_label(who)),
            said.join("\n\n"),
            "Change Install for",
            apply,
        );
    }
}

/// What Every user changes in the package as it is, in words; `None` when it already
/// installs for every user.
fn every_user_effects(p: &Project) -> Option<String> {
    if p.deployment.install_as == InstallAs::System && p.per_user.installer.is_some() {
        return None;
    }
    let mut probe = p.clone();
    let keys = every_user(&mut probe);
    let mut said = vec!["The package installs as SYSTEM with administrator rights.".to_string()];
    if let Some(inst) = &probe.per_user.installer {
        let file = if inst.file.is_empty() {
            "The installer".to_string()
        } else {
            inst.file.clone()
        };
        said.push(format!(
            "{file} runs once for each user at logon, through Active Setup, as that user."
        ));
    }
    if let Some(i) = keys.iter().find_map(|k| {
        k.strip_prefix("install[")?
            .split(']')
            .next()?
            .parse::<usize>()
            .ok()
    }) {
        said.push(format!(
            "Install step {}, which ran it as SYSTEM, is turned off.",
            i + 1
        ));
    }
    Some(said.join(" "))
}

/// Install for: Every user, asked first, as it moves the installer into the per-user part.
pub(super) fn choose_every_user(c: Ctx) {
    if c.read_only() {
        c.say("The package is open read-only");
        return;
    }
    let Some(text) = c
        .project
        .with_untracked(|p| p.as_ref().and_then(every_user_effects))
    else {
        return;
    };
    c.confirm(
        "Install for every user",
        text,
        "Install for every user",
        move || apply_every_user(c),
    );
}

/// Install for: Every user, through [`Ctx::edit_keys`], without asking; noted in the
/// activity list.
pub fn apply_every_user(c: Ctx) {
    let Some(mut probe) = c.project.get_untracked() else {
        return;
    };
    let text = every_user_effects(&probe).unwrap_or_default();
    let keys = every_user(&mut probe);
    let name = c.package_name();
    c.edit_keys(keys, |p| {
        every_user(p);
    });
    c.log(format!("{name}: Install for is every user now. {text}"));
}

/// What Install for means for the package as it is now, shown where it is chosen (General)
/// and where it matters (Per user).
pub(super) fn install_for_note(c: Ctx) -> impl IntoView {
    move || {
        c.project.with(|p| {
            let p = p.as_ref()?;
            let admin = if p.deployment.require_admin {
                "with administrator rights"
            } else {
                "without requiring administrator rights"
            };
            let (class, text) = match (p.deployment.install_as, &p.per_user.installer) {
                (InstallAs::User, _) if p.per_user.is_active() => (
                    "warn-text",
                    format!("Runs as the signed-in user, {admin}. The settings in Per user need a package that installs as SYSTEM; they are not used and are reported until they are removed or Install for changes."),
                ),
                (InstallAs::User, _) => (
                    "note",
                    format!("Runs as the signed-in user, {admin}: Intune's Install behavior User, SCCM's Install for user. Per user does not apply."),
                ),
                (InstallAs::System, Some(inst)) => {
                    let file = if inst.file.trim().is_empty() { "The installer (not chosen yet)".to_string() } else { inst.file.clone() };
                    let step = installer_step(p, Some(inst.file.trim()), false)
                        .filter(|_| !inst.file.trim().is_empty())
                        .map(|i| format!(" Install step {}, which ran it as SYSTEM, is turned off.", i + 1))
                        .unwrap_or_default();
                    (
                        "note",
                        format!("Installs as SYSTEM, {admin}. {file} runs once for each user at logon through Active Setup (see Per user).{step}"),
                    )
                }
                (InstallAs::System, None) if p.per_user.is_active() => (
                    "note",
                    format!("Installs once for the computer as SYSTEM, {admin}. The settings in Per user reach each user at logon through Active Setup."),
                ),
                (InstallAs::System, None) => (
                    "note",
                    format!("Installs once for the computer as SYSTEM, {admin}."),
                ),
            };
            Some(view! { <p class=format!("{class} consequence") role="status">{text}</p> })
        })
    }
}

// ---------------------------------------------------------------- .reg import

/// The machine part of a `.reg` file as a Post-Install step.
pub(super) fn machine_step(name: &str, script: String) -> Action {
    Action {
        description: Some(format!("Registry settings from {name}")),
        phase: Phase::Post,
        script: Some(script),
        ..Action::default()
    }
}

/// The file name of a path.
pub fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

/// Puts a converted `.reg` file's HKCU values into the per-user part and its machine keys,
/// if any, into a new Post-Install step at the end. Says what went where.
pub(super) fn take_reg(c: Ctx, name: &str, r: RegImport) {
    let values = r.per_user.len();
    let machine = !r.script.trim().is_empty();
    let step = machine.then(|| machine_step(name, r.script));
    c.edit(|p| {
        p.per_user.registry.extend(r.per_user);
        if let Some(a) = step {
            p.install.push(a);
        }
    });
    c.note(match (values, machine) {
        (0, false) => format!("{name} has nothing to import"),
        (0, true) => format!(
            "{name} has no HKEY_CURRENT_USER keys; its machine keys went into a Post-Install step"
        ),
        (n, false) => format!("{n} value(s) from {name} for each user"),
        (n, true) => format!(
            "{n} value(s) from {name} for each user; its machine keys went into a Post-Install step"
        ),
    });
}

// ---------------------------------------------------------------- values

/// A registry value as the text in its field: lines for MultiString, hex bytes for Binary.
fn value_text(v: &PerUserValue) -> String {
    match &v.value {
        None => String::new(),
        Some(ParamValue::Array(items)) if v.kind == RegistryType::Binary => items
            .iter()
            .map(|i| match i {
                ParamValue::Int(n) => format!("{n:02x}"),
                other => param_text(other),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(ParamValue::Array(items)) => {
            items.iter().map(param_text).collect::<Vec<_>>().join("\n")
        }
        Some(other) => param_text(other),
    }
}

/// The field's text as a value of `kind`. A number that does not parse stays text, for
/// validation to point at.
fn parse_value(kind: RegistryType, text: &str) -> Option<ParamValue> {
    match kind {
        RegistryType::Key => None,
        _ if text.trim().is_empty() => None,
        RegistryType::MultiString => Some(ParamValue::Array(
            text.lines()
                .filter(|l| !l.is_empty())
                .map(|l| ParamValue::String(l.to_string()))
                .collect(),
        )),
        RegistryType::DWord | RegistryType::QWord => Some(
            text.trim()
                .parse::<i64>()
                .map(ParamValue::Int)
                .unwrap_or_else(|_| ParamValue::String(text.trim().to_string())),
        ),
        _ => Some(ParamValue::String(text.to_string())),
    }
}

fn placeholder(kind: RegistryType) -> &'static str {
    match kind {
        RegistryType::String => "text",
        RegistryType::ExpandString => r"%APPDATA%\Contoso",
        RegistryType::DWord => "1, or 0x1",
        RegistryType::QWord => "a whole number",
        RegistryType::Binary => "de,ad,be,ef",
        RegistryType::MultiString | RegistryType::Key => "",
    }
}

fn read<T: Default>(c: Ctx, f: impl FnOnce(&Project) -> T) -> T {
    c.project.with(|p| p.as_ref().map(f).unwrap_or_default())
}

fn value<T>(c: Ctx, i: usize, f: impl FnOnce(&PerUserValue) -> T) -> Option<T> {
    c.project
        .with(|p| p.as_ref().and_then(|p| p.per_user.registry.get(i)).map(f))
}

fn edit_value(c: Ctx, i: usize, field: &str, f: impl FnOnce(&mut PerUserValue)) {
    c.edit_at(format!("per_user.registry[{i}].{field}"), |p| {
        if let Some(v) = p.per_user.registry.get_mut(i) {
            f(v);
        }
    });
}

fn file<T>(c: Ctx, i: usize, f: impl FnOnce(&PerUserFile) -> T) -> Option<T> {
    c.project
        .with(|p| p.as_ref().and_then(|p| p.per_user.files.get(i)).map(f))
}

fn edit_file(c: Ctx, i: usize, field: &str, f: impl FnOnce(&mut PerUserFile)) {
    c.edit_at(format!("per_user.files[{i}].{field}"), |p| {
        if let Some(v) = p.per_user.files.get_mut(i) {
            f(v);
        }
    });
}

fn installer<T: Default>(c: Ctx, f: impl FnOnce(&PerUserInstaller) -> T) -> T {
    c.project.with(|p| {
        p.as_ref()
            .and_then(|p| p.per_user.installer.as_ref())
            .map(f)
            .unwrap_or_default()
    })
}

fn edit_installer(c: Ctx, field: &str, f: impl FnOnce(&mut PerUserInstaller)) {
    c.edit_at(format!("per_user.installer.{field}"), |p| {
        if let Some(v) = p.per_user.installer.as_mut() {
            f(v);
        }
    });
}

/// A text field; `key` names it as diagnostics do. `list` names a datalist to offer, `""`
/// none.
fn line(
    key: String,
    label: &'static str,
    mono: bool,
    list: &'static str,
    placeholder: impl Fn() -> String + Send + Sync + 'static,
    get: impl Fn() -> String + Send + Sync + 'static,
    set: impl Fn(String) + 'static,
) -> impl IntoView {
    let c = ctx();
    view! {
        <div class="field" data-key=key>
            <label>{label}</label>
            <input type="text" class:mono=mono aria-label=label list=(!list.is_empty()).then_some(list)
                prop:placeholder=placeholder
                prop:value=get
                prop:readOnly=move || c.read_only()
                on:input=move |ev| set(event_target_value(&ev)) />
        </div>
    }
}

fn registry_row(c: Ctx, i: usize) -> impl IntoView {
    let kind = Memo::new(move |_| value(c, i, |v| v.kind).unwrap_or_default());
    let delete = Memo::new(move |_| value(c, i, |v| v.delete).unwrap_or(false));
    // Rebuilt when the type or delete changes, never while typing the value.
    let value_field = move || {
        let k = kind.get();
        let get = move || value(c, i, value_text).unwrap_or_default();
        let set =
            move |text: String| edit_value(c, i, "value", |v| v.value = parse_value(v.kind, &text));
        if delete.get() {
            view! { <div class="field"><label>"Value"</label><span class="inherit">"Removed, nothing is set"</span></div> }.into_any()
        } else if k == RegistryType::Key {
            view! { <div class="field"><label>"Value"</label><span class="inherit">"Only creates the key"</span></div> }.into_any()
        } else if k == RegistryType::MultiString {
            view! {
                <div class="field">
                    <label>"Value (one string per line)"</label>
                    <textarea class="mono" rows="2" aria-label="Value"
                        prop:value=get
                        prop:readOnly=move || c.read_only()
                        on:input=move |ev| set(event_target_value(&ev))></textarea>
                </div>
            }
            .into_any()
        } else {
            line(
                format!("per_user.registry[{i}].value"),
                "Value",
                true,
                "",
                move || placeholder(k).to_string(),
                get,
                set,
            )
            .into_any()
        }
    };
    view! {
        <div class="pu-row" data-key=format!("per_user.registry[{i}]") on:click=move |_| c.span.set(Some("per_user".into()))>
            <div class="pu-head"><b>{format!("Value {}", i + 1)}</b><span class="spacer"></span>
                <button aria-label=format!("Remove value {}", i + 1) class="btn small" type="button" prop:disabled=move || c.read_only()
                    on:click=move |_| c.remove(format!("Value {} removed", i + 1), |p| { if i < p.per_user.registry.len() { p.per_user.registry.remove(i); } })>"Remove"</button>
            </div>
            <div class="grid">
                <div class="field wide">
                    <label>"Key under HKEY_CURRENT_USER"</label>
                    <input type="text" class="mono" aria-label="Key" placeholder="Software\\Contoso\\App"
                        prop:value=move || value(c, i, |v| v.key.clone()).unwrap_or_default()
                        prop:readOnly=move || c.read_only()
                        on:input=move |ev| { let t = event_target_value(&ev); edit_value(c, i, "key", |v| v.key = t) } />
                </div>
                <div class="field">
                    <label>{move || if delete.get() { "Name (empty: the whole key)" } else { "Name (empty: the default value)" }}</label>
                    <input type="text" class="mono" aria-label="Name"
                        prop:value=move || value(c, i, |v| v.name.clone()).unwrap_or_default()
                        prop:readOnly=move || c.read_only()
                        on:input=move |ev| { let t = event_target_value(&ev); edit_value(c, i, "name", |v| v.name = t) } />
                </div>
                <div class="field">
                    <label>"Type"</label>
                    <select aria-label="Type" prop:disabled=move || c.read_only() || delete.get()
                        on:change=move |ev| {
                            let t = event_target_value(&ev);
                            let Some(new) = RegistryType::ALL.into_iter().find(|k| k.as_str() == t) else { return };
                            edit_value(c, i, "type", |v| {
                                v.value = parse_value(new, &value_text(v));
                                v.kind = new;
                            });
                        }>
                        {RegistryType::ALL.into_iter().map(|k| view! {
                            <option value=k.as_str() selected=move || kind.get() == k>{k.as_str()}</option>
                        }).collect_view()}
                    </select>
                </div>
                {value_field}
                <label class="toggle"><input type="checkbox"
                    prop:checked=move || delete.get()
                    prop:disabled=move || c.read_only()
                    on:change=move |ev| { let d = event_target_checked(&ev); edit_value(c, i, "delete", |v| v.delete = d) } />
                    <span>"Delete"<small>"Remove the value, or with no name the whole key."</small></span></label>
            </div>
        </div>
    }
}

const BASES: [(ProfileFolder, &str); 5] = [
    (ProfileFolder::AppData, r"AppData (roaming, %APPDATA%)"),
    (
        ProfileFolder::LocalAppData,
        r"LocalAppData (%LOCALAPPDATA%)",
    ),
    (ProfileFolder::Profile, r"Profile (%USERPROFILE%)"),
    (ProfileFolder::Desktop, "Desktop"),
    (ProfileFolder::Documents, "Documents"),
];

fn file_row(c: Ctx, i: usize) -> impl IntoView {
    view! {
        <div class="pu-row" data-key=format!("per_user.files[{i}]") on:click=move |_| c.span.set(Some("per_user".into()))>
            <div class="pu-head"><b>{format!("File {}", i + 1)}</b><span class="spacer"></span>
                <button aria-label=format!("Remove file {}", i + 1) class="btn small" type="button" prop:disabled=move || c.read_only()
                    on:click=move |_| c.remove(format!("File {} removed", i + 1), |p| { if i < p.per_user.files.len() { p.per_user.files.remove(i); } })>"Remove"</button>
            </div>
            <div class="grid">
                {line(format!("per_user.files[{i}].source"), "File in SupportFiles\\PerUser", true, "pu-sources", || "settings.json".into(),
                    move || file(c, i, |f| f.source.clone()).unwrap_or_default(),
                    move |t| edit_file(c, i, "source", |f| f.source = t))}
                <div class="field">
                    <label>"Into"</label>
                    <select aria-label="Profile folder" prop:disabled=move || c.read_only()
                        on:change=move |ev| {
                            let t = event_target_value(&ev);
                            let Some(base) = ProfileFolder::ALL.into_iter().find(|b| b.as_str() == t) else { return };
                            edit_file(c, i, "base", |f| f.base = base);
                        }>
                        {BASES.into_iter().map(|(b, l)| view! {
                            <option value=b.as_str() selected=move || file(c, i, |f| f.base == b).unwrap_or(false)>{l}</option>
                        }).collect_view()}
                    </select>
                </div>
                {line(format!("per_user.files[{i}].destination"), "Folder under it (empty: the folder itself)", true, "", || "Contoso\\App".into(),
                    move || file(c, i, |f| f.destination.clone()).unwrap_or_default(),
                    move |t| edit_file(c, i, "destination", |f| f.destination = t))}
                <label class="toggle"><input type="checkbox"
                    prop:checked=move || file(c, i, |f| f.overwrite).unwrap_or(true)
                    prop:disabled=move || c.read_only()
                    on:change=move |ev| { let o = event_target_checked(&ev); edit_file(c, i, "overwrite", |f| f.overwrite = o) } />
                    <span>"Replace the user's copy"<small>"Off: only copied when the user has none."</small></span></label>
            </div>
        </div>
    }
}

fn installer_fields(c: Ctx) -> impl IntoView {
    // The package then installs for the computer: the installer goes back to its step.
    let remove = move |_| install_for(c, InstallAs::System);
    view! {
        <div class="grid">
            {line("per_user.installer.file".into(), "Installer in Files", true, "pu-installers", || "UserSetup.exe".into(),
                move || installer(c, |i| i.file.clone()),
                move |t| edit_installer(c, "file", |i| i.file = t))}
            {line("per_user.installer.arguments".into(), "Arguments", true, "", || "/VERYSILENT /CURRENTUSER".into(),
                move || installer(c, |i| i.arguments.clone()),
                move |t| edit_installer(c, "arguments", |i| i.arguments = t))}
            {line("per_user.installer.success_exit_codes".into(), "Success exit codes", true, "", || "0".into(),
                move || installer(c, |i| i.success_exit_codes.iter().map(i64::to_string).collect::<Vec<_>>().join(", ")),
                move |t| {
                    let parsed: Result<Vec<i64>, _> = t.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::parse).collect();
                    if let Ok(list) = parsed { edit_installer(c, "success_exit_codes", |i| i.success_exit_codes = list) }
                })}
            {line("per_user.installer.uninstall_name".into(), "Uninstall display name", false, "", move || read(c, |p| p.app.name.clone()),
                move || installer(c, |i| i.uninstall_name.clone()),
                move |t| edit_installer(c, "uninstall_name", |i| i.uninstall_name = t))}
            {line("per_user.installer.uninstall_arguments".into(), "Uninstall arguments", true, "", || "/VERYSILENT".into(),
                move || installer(c, |i| i.uninstall_arguments.clone()),
                move |t| edit_installer(c, "uninstall_arguments", |i| i.uninstall_arguments = t))}
        </div>
        <p class="note">"After the uninstall, at each user's next logon, the cleanup runs the uninstaller the installer registered under the user's Uninstall key. It is found by the display name, matched exactly unless it has * or ? (empty: the application name). Without uninstall arguments the uninstaller runs as registered; an MSI gets /qn."</p>
        <div class="row-actions">
            <button class="btn small" type="button" prop:disabled=move || c.read_only() on:click=remove>"Remove the installer"</button>
        </div>
    }
}

pub fn view() -> impl IntoView {
    let c = ctx();
    c.span.set(Some("per_user".into()));
    let sources = RwSignal::new(Vec::<String>::new());
    let installers = RwSignal::new(Vec::<String>::new());
    let load = move || {
        let Some(dir) = c.project_dir() else { return };
        spawn_local(async move {
            for (folder, list) in [("per-user", sources), ("files", installers)] {
                if let Ok(v) = api::call::<Vec<String>>(
                    "package_folder_files",
                    json!({ "project_dir": dir.clone(), "folder": folder }),
                )
                .await
                {
                    list.try_set(v);
                }
            }
        });
    };
    load();
    let open_folder = move |_| {
        let Some(dir) = c.project_dir() else { return };
        spawn_local(async move {
            if let Err(e) = api::run(
                "open_package_folder",
                json!({ "project_dir": dir, "folder": "per-user" }),
            )
            .await
            {
                c.say(e);
            }
        });
    };

    let key = move || read(c, |p| p.per_user.key_for(&p.app));
    let version = move || {
        read(c, |p| PerUser::active_setup_version(&p.app)).unwrap_or_else(|| {
            "needs a version of up to four numbers and a numeric revision".into()
        })
    };
    let stub = move || {
        c.preview.with(|p| {
            p.as_ref()
                .and_then(|p| p.files.iter().find(|f| f.role == files::PER_USER))
                .map(|f| f.name.clone())
                .unwrap_or_else(|| "written once there is something below".into())
        })
    };
    let registry_rows = move || read(c, |p| (0..p.per_user.registry.len()).collect::<Vec<_>>());
    let file_rows = move || read(c, |p| (0..p.per_user.files.len()).collect::<Vec<_>>());
    let has_installer = Memo::new(move |_| read(c, |p| p.per_user.installer.is_some()));

    // A .reg file picked, or dropped on the window while this step is open.
    let import_path = move |path: String| {
        spawn_local(async move {
            match api::call::<RegImport>(
                "reg_to_powershell",
                json!({ "path": path.clone(), "mode": "per-user" }),
            )
            .await
            {
                Ok(r) => take_reg(c, &file_name(&path), r),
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

    view! {
        {head("Per user", "What every user gets in their own profile: registry values under HKEY_CURRENT_USER, files in the profile folders, and an installer that only installs per user.")}
        {diagnostics(Step::PerUser)}
        <datalist id="pu-sources">
            {move || sources.get().into_iter().map(|f| view! { <option value=f></option> }).collect_view()}
        </datalist>
        <datalist id="pu-installers">
            {move || installers.get().into_iter().map(|f| view! { <option value=f></option> }).collect_view()}
        </datalist>
        <Show when=move || super::as_user(c)>
            <section class="group">
                <h3>"Not used while the package installs for the signed-in user"</h3>
                <p class="warn-text">"A package that runs as the user cannot register Active Setup, so nothing on this step reaches anyone. Install for every user or for the computer to use it."</p>
                <div class="row-actions">
                    <button class="btn" type="button" on:click=move |_| c.jump("deployment.install_as")>"Change Install for in General"</button>
                </div>
            </section>
        </Show>
        <Show when=move || !super::as_user(c)>
            {install_for_note(c)}
        </Show>
        <section class="group">
            <h3>"How it reaches each user"</h3>
            <p class="note">"A package that installs as SYSTEM cannot write into a user's profile. What is listed here goes into a small script that Windows runs through Active Setup as each user: the signed-in user gets it during the install, every other user at their next logon. Each user gets it once per version and revision. Nothing is written into other users' profiles directly."</p>
            <dl class="kv">
                <dt>"Active Setup key"</dt><dd class="mono">{key}</dd>
                <dt>"Version"</dt><dd class="mono">{version}</dd>
                <dt>"Script"</dt><dd class="mono">{stub}</dd>
            </dl>
            <div class="grid mt-12">
                {line("per_user.key".into(), "Key (empty: vendor and name)", true, "", key,
                    move || read(c, |p| p.per_user.key.clone()),
                    move |t| c.edit_at("per_user.key", |p| p.per_user.key = t))}
            </div>
            <div class="toggles mt-12">
                <label class="toggle"><input type="checkbox"
                    prop:checked=move || read(c, |p| p.per_user.cleanup_on_uninstall)
                    prop:disabled=move || c.read_only()
                    on:change=move |ev| { let v = event_target_checked(&ev); c.edit_at("per_user.cleanup_on_uninstall", |p| p.per_user.cleanup_on_uninstall = v) } />
                    <span>"Remove from each user at uninstall"<small>"At each user's next logon after the uninstall, what was put in the profile is removed. Off leaves the users' data alone."</small></span></label>
            </div>
        </section>
        <section class="group">
            <h3>"Registry values"</h3>
            <For each=registry_rows key=|i| *i children=move |i| registry_row(c, i) />
            <Show when=move || registry_rows().is_empty()>
                <p class="note">"No values. Import a .reg file exported from a configured profile, or add them one by one."</p>
            </Show>
            <div class="row-actions">
                <button class="btn" type="button" prop:disabled=move || c.read_only()
                    on:click=move |_| c.edit(|p| p.per_user.registry.push(PerUserValue::default()))>"+ Value"</button>
                <button class="btn" type="button" prop:disabled=move || c.read_only() on:click=import_reg>"Import .reg…"</button>
            </div>
        </section>
        <section class="group">
            <h3>"Files"</h3>
            <For each=file_rows key=|i| *i children=move |i| file_row(c, i) />
            <Show when=move || file_rows().is_empty()>
                <p class="note">"No files. Put them in the package's SupportFiles\\PerUser folder, then add them here."</p>
            </Show>
            <div class="row-actions">
                <button class="btn" type="button" prop:disabled=move || c.read_only()
                    on:click=move |_| c.edit(|p| {
                        let source = sources.get_untracked().into_iter().find(|s| !p.per_user.files.iter().any(|f| f.source.eq_ignore_ascii_case(s))).unwrap_or_default();
                        p.per_user.files.push(PerUserFile { source, ..PerUserFile::default() });
                    })>"+ File"</button>
                <button class="btn" type="button" on:click=open_folder>"Open SupportFiles\\PerUser"</button>
                <button class="btn" type="button" on:click=move |_| load()>"Refresh the file list"</button>
            </div>
        </section>
        <section class="group">
            <h3>"Installer for each user"</h3>
            <Show when=move || has_installer.get()
                fallback=move || view! {
                    <p class="note">"No installer runs for each user. For an application that only installs per user, run its installer here; the package then installs as SYSTEM (General, Install for: Every user) and its own install step is turned off."</p>
                    <div class="row-actions">
                        <button class="btn" type="button" prop:disabled=move || c.read_only()
                            on:click=move |_| choose_every_user(c)>"+ Run the installer for each user"</button>
                    </div>
                }>
                {installer_fields(c)}
            </Show>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::{App, SourceInfo};

    fn project() -> Project {
        let mut p = Project::new(App::new("Contoso", "App", "1.0"));
        p.source = Some(SourceInfo {
            file: "AppSetup.exe".into(),
            sha256: None,
            framework: None,
            product_code: None,
            upgrade_code: None,
            product_version: None,
            signer: None,
            shortcuts: Vec::new(),
            file_types: Vec::new(),
            properties: Default::default(),
        });
        p.install = vec![
            Action::command(Phase::Pre, "Show-ADTInstallationWelcome", "Close the app"),
            Action::command(Phase::Main, "Start-ADTProcess", "Install")
                .with("FilePath", r"$($adtSession.DirFiles)\AppSetup.exe")
                .with("ArgumentList", "/VERYSILENT"),
        ];
        p
    }

    #[test]
    fn every_user_takes_the_installer_and_gives_it_back() {
        let mut p = project();
        p.deployment.install_as = InstallAs::User;
        let keys = every_user(&mut p);
        assert_eq!(p.deployment.install_as, InstallAs::System);
        assert!(p.deployment.require_admin);
        let inst = p.per_user.installer.clone().unwrap();
        assert_eq!(
            (inst.file.as_str(), inst.arguments.as_str()),
            ("AppSetup.exe", "/VERYSILENT")
        );
        assert!(!p.install[1].enabled && p.install[0].enabled);
        assert!(keys.contains(&"install[1].enabled".to_string()));
        assert!(keys.contains(&"per_user.installer".to_string()));
        // A second time changes nothing more.
        assert_eq!(every_user(&mut p).len(), 2);

        let (keys, step) = installer_back(&mut p);
        assert_eq!(step, Some(1));
        assert!(p.install[1].enabled && p.per_user.installer.is_none());
        assert_eq!(keys, ["per_user.installer", "install[1].enabled"]);
    }

    #[test]
    fn every_user_runs_an_msi_quietly() {
        let mut p = project();
        p.source.as_mut().unwrap().file = "App.msi".into();
        p.install[1] = Action::command(Phase::Main, "Start-ADTMsiProcess", "Install")
            .with("Action", "Install")
            .with("FilePath", "App.msi")
            .with(
                "AdditionalArgumentList",
                ParamValue::Array(vec![ParamValue::String("ALLUSERS=1".into())]),
            );
        every_user(&mut p);
        let inst = p.per_user.installer.unwrap();
        assert_eq!(
            (inst.file.as_str(), inst.arguments.as_str()),
            ("App.msi", "/qn ALLUSERS=1")
        );
    }

    #[test]
    fn values_round_trip_through_their_text() {
        let v = |kind, text: &str| PerUserValue {
            kind,
            value: parse_value(kind, text),
            ..PerUserValue::default()
        };
        assert_eq!(v(RegistryType::DWord, "8").value, Some(ParamValue::Int(8)));
        assert_eq!(
            v(RegistryType::DWord, "0x1f").value,
            Some(ParamValue::String("0x1f".into()))
        );
        assert_eq!(value_text(&v(RegistryType::MultiString, "a\nb")), "a\nb");
        assert_eq!(v(RegistryType::Key, "x").value, None);
        let bin = PerUserValue {
            kind: RegistryType::Binary,
            value: Some(ParamValue::Array(vec![
                ParamValue::Int(222),
                ParamValue::Int(1),
            ])),
            ..PerUserValue::default()
        };
        assert_eq!(value_text(&bin), "de,01");
        assert_eq!(
            relative_to_files(r"$adtSession.DirFiles\sub\a.exe"),
            r"sub\a.exe"
        );
        assert_eq!(relative_to_files("'a.exe'"), "a.exe");
    }
}
