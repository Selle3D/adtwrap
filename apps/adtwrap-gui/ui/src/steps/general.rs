//! 1 General: the template, the application, the session switches, `config.psd1`
//! overrides and Company Portal metadata.

use adtwrap_types::{Arch, DeployMode, InstallAs};
use leptos::prelude::*;

use super::{diagnostics, head, per_user};
use crate::config_table::{config_table, with_key};
use crate::state::{Step, ctx};
use crate::widgets::*;

/// The three choices of Install for. Every user is SYSTEM with an installer in the
/// per-user part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum For {
    Computer,
    EveryUser,
    User,
}

/// Every return code with what it means to Intune and Configuration Manager, from the lists
/// above it.
fn return_code_table() -> impl IntoView {
    let c = ctx();
    let rows = move || {
        c.project.with(|p| {
            p.as_ref()
                .map(|p| p.deployment.return_codes())
                .unwrap_or_default()
        })
    };
    view! {
        <table class="list mt-10" aria-label="Return codes">
            <thead><tr><th>"Code"</th><th>"Intune and Configuration Manager"</th></tr></thead>
            <tbody>
                {move || rows().into_iter().map(|(code, kind)| view! {
                    <tr><td class="mono">{code.to_string()}</td><td>{kind.label()}</td></tr>
                }).collect_view()}
            </tbody>
        </table>
    }
}

/// The fields behind More options, by key.
const MORE: &[&str] = &[
    "app.author",
    "app.script_version",
    "deployment.install_name",
    "deployment.install_title",
    "deployment.success_exit_codes",
    "deployment.reboot_exit_codes",
    "deployment.hard_reboot_exit_codes",
    "deployment.retry_exit_codes",
    "deployment.failure_exit_codes",
    "deployment.oobe_detection",
    "deployment.session_detection",
    "deployment.terminal_server_mode",
    "deployment.mount_wim",
    "config",
];

const ARCH: &[(&str, &str)] = &[("x64", "x64"), ("x86", "x86"), ("arm64", "arm64")];
const MODES: &[(DeployMode, &str)] = &[
    (DeployMode::Auto, "Auto"),
    (DeployMode::Interactive, "Interactive"),
    (DeployMode::NonInteractive, "NonInteractive"),
    (DeployMode::Silent, "Silent"),
];

pub fn view() -> impl IntoView {
    let c = ctx();
    c.span.set(Some("session".into()));
    let icon = move || {
        let url = c.open.with(|o| o.as_ref().and_then(|o| o.icon.clone()));
        let name = c
            .project
            .with(|p| p.as_ref().map(|p| p.app.name.clone()).unwrap_or_default());
        app_icon(url, name, "lg")
    };
    // Takes the icon from a PNG, ICO, EXE or MSI; `None` asks for the file.
    let set_icon = move |source: Option<String>| c.set_icon(source);
    let change_icon = move |_| set_icon(None);
    // The installer already in Files, when the package has one.
    let installer = move || {
        let file = c.project.with(|p| {
            p.as_ref()
                .and_then(|p| p.source.as_ref().map(|s| s.file.clone()))
        })?;
        let dir = c.open.with(|o| o.as_ref().map(|o| o.project_dir.clone()))?;
        (!file.is_empty()).then(|| format!(r"{dir}\Files\{file}"))
    };
    let install_for = move || {
        c.project.with(|p| {
            p.as_ref().map(|p| match p.deployment.install_as {
                InstallAs::User => For::User,
                InstallAs::System if p.per_user.installer.is_some() => For::EveryUser,
                InstallAs::System => For::Computer,
            })
        })
    };
    // Problems in the fold are counted on it, so a closed fold does not hide them.
    let folded_problems = move || {
        c.preview.with(|p| {
            p.as_ref().map_or(0, |p| {
                p.diagnostics
                    .iter()
                    .filter(|d| MORE.iter().any(|k| d.location.starts_with(k)))
                    .count()
            })
        })
    };
    let config = Signal::derive(move || {
        c.project
            .with(|p| p.as_ref().map(|p| p.config.clone()).unwrap_or_default())
    });
    let set_config = move |s: String, k: String, v| {
        c.edit_at(format!("config.{s}.{k}"), |p| {
            with_key(&mut p.config, s, k, v)
        });
    };
    let mode = move || {
        c.project
            .with(|p| p.as_ref().map(|p| p.deployment.deploy_mode))
    };

    view! {
        {head("General", "What is being packaged, and how the session behaves. The command line can still override the deploy mode.")}
        {diagnostics(Step::General)}
        {crate::templates::template_box()}
        <section class="group">
            <h3>"Application"</h3>
            <div class="app-block">
                <div class="icon-col" data-key="app.icon">
                    <span class="field-label">"Icon"</span>
                    {icon}
                    <button class="btn small" type="button" prop:disabled=move || c.read_only() on:click=change_icon>"Change…"</button>
                    <Show when=move || installer().is_some()>
                        <button class="btn small" type="button" prop:disabled=move || c.read_only()
                            on:click=move |_| set_icon(installer())>"From the installer"</button>
                    </Show>
                    <span class="inherit">"PNG, or the icon of an EXE or MSI"</span>
                </div>
                <div class="grid">
                    {text("Vendor", "app.vendor", |p| p.app.vendor.clone(), |p, v| p.app.vendor = v)}
                    {text("Name", "app.name", |p| p.app.name.clone(), |p, v| p.app.name = v)}
                    {text("Version", "app.version", |p| p.app.version.clone(), |p, v| p.app.version = v)}
                    {select("Architecture", "app.arch", ARCH, |p| p.app.arch.as_str().to_string(), |p, v| {
                        if let Some(a) = untag::<Arch>(&v) { p.app.arch = a }
                    })}
                    {text("Language", "app.lang", |p| p.app.lang.clone(), |p, v| p.app.lang = v)}
                    {text("Revision", "app.revision", |p| p.app.revision.clone(), |p, v| p.app.revision = v)}
                    {area_opt("Description", "app.description", |p| p.app.description.clone(), |p, v| p.app.description = v)}
                </div>
            </div>
        </section>
        <section class="group">
            <h3>"Deployment"</h3>
            <div class="field" style="margin-bottom:12px" data-key="deployment.deploy_mode">
                <label>"Deploy mode"</label>
                <div class="seg" role="group" aria-label="Deploy mode">
                    {MODES.iter().map(|(m, l)| {
                        let m = *m;
                        view! { <button type="button" aria-pressed=move || (mode() == Some(m)).to_string()
                            on:click=move |_| c.edit_at("deployment.deploy_mode", |p| p.deployment.deploy_mode = m)>{*l}</button> }
                    }).collect_view()}
                </div>
            </div>
            <div class="field" style="margin-bottom:12px" data-key="deployment.install_as">
                <label>"Install for"</label>
                <div class="seg" role="group" aria-label="Install for">
                    <button type="button" aria-pressed=move || (install_for() == Some(For::Computer)).to_string()
                        on:click=move |_| per_user::install_for(c, InstallAs::System)>"The computer (SYSTEM)"</button>
                    <button type="button" aria-pressed=move || (install_for() == Some(For::EveryUser)).to_string()
                        on:click=move |_| per_user::choose_every_user(c)>"Every user (Active Setup)"</button>
                    <button type="button" aria-pressed=move || (install_for() == Some(For::User)).to_string()
                        on:click=move |_| per_user::install_for(c, InstallAs::User)>"The signed-in user"</button>
                </div>
                <span class="hint">"Intune's Install behavior and SCCM's installation behavior."</span>
                {per_user::install_for_note(c)}
            </div>
            <div class="toggles">
                {toggle("Require administrator", "deployment.require_admin", "Stop when not elevated.", |p| p.deployment.require_admin, |p, v| p.deployment.require_admin = v)}
                {toggle("Report 3010 as success", "deployment.suppress_reboot_exit_code", "SuppressRebootPassThru: a pending restart is not a failure.", |p| p.deployment.suppress_reboot_exit_code, |p, v| p.deployment.suppress_reboot_exit_code = v)}
            </div>
            <details class="more" prop:open=move || c.general_more.get()
                on:toggle=move |ev| {
                    let open = event_target::<web_sys::HtmlElement>(&ev).has_attribute("open");
                    c.set_general_more(open);
                }>
                <summary>"More options"<span class="inherit">"Author, script version, install name and title, session switches, exit codes, config.psd1"</span>
                    {move || match folded_problems() { 0 => None, n => Some(view! { <span class="badge warn">{format!("{n} problem{}", if n == 1 { "" } else { "s" })}</span> }) }}</summary>
                <div class="grid mt-12">
                    {text_opt("Author", "app.author", |p| p.app.author.clone(), |p, v| p.app.author = v)}
                    {text("Script version", "app.script_version", |p| p.app.script_version.clone(), |p, v| p.app.script_version = v)}
                    {text_opt("Install name", "deployment.install_name", |p| p.deployment.install_name.clone(), |p, v| p.deployment.install_name = v)}
                    {text_opt("Install title", "deployment.install_title", |p| p.deployment.install_title.clone(), |p, v| p.deployment.install_title = v)}
                    {ints("Success exit codes", "deployment.success_exit_codes", |p| p.deployment.success_exit_codes.clone(), |p, v| p.deployment.success_exit_codes = v)}
                    {ints("Restart exit codes", "deployment.reboot_exit_codes", |p| p.deployment.reboot_exit_codes.clone(), |p, v| p.deployment.reboot_exit_codes = v)}
                    {ints("Hard restart codes", "deployment.hard_reboot_exit_codes", |p| p.deployment.hard_reboot_exit_codes.clone(), |p, v| p.deployment.hard_reboot_exit_codes = v)}
                    {ints("Retry codes", "deployment.retry_exit_codes", |p| p.deployment.retry_exit_codes.clone(), |p, v| p.deployment.retry_exit_codes = v)}
                    {ints("Failure codes", "deployment.failure_exit_codes", |p| p.deployment.failure_exit_codes.clone(), |p, v| p.deployment.failure_exit_codes = v)}
                </div>
                <p class="hint mt-10">"Hard restart codes are restart codes the deployment tools treat as a hard restart; the other restart codes are soft. Retry codes mean the install did not run and is tried again later. Any code not listed fails."</p>
                {return_code_table()}
                <div class="toggles mt-12">
                    {toggle("OOBE detection", "deployment.oobe_detection", "Switch to Silent while Windows setup runs.", |p| p.deployment.oobe_detection, |p, v| p.deployment.oobe_detection = v)}
                    {toggle("Session detection", "deployment.session_detection", "In Auto mode, decide whether a UI can be shown.", |p| p.deployment.session_detection, |p, v| p.deployment.session_detection = v)}
                    {toggle("Terminal Server mode", "deployment.terminal_server_mode", "Put RDS hosts in install mode for the run.", |p| p.deployment.terminal_server_mode, |p, v| p.deployment.terminal_server_mode = v)}
                    {toggle("Mount WIM", "deployment.mount_wim", "Mount the first WIM in Files.", |p| p.deployment.mount_wim, |p, v| p.deployment.mount_wim = v)}
                </div>
                <h4 style="margin:16px 0 6px">"Toolkit config (config.psd1)"</h4>
                <p class="note gap-below">"Values written into Config\\config.psd1 for this package. A template puts its values here when it is chosen; the template's branding is added at build."</p>
                {config_table(config, set_config, Signal::derive(move || c.read_only()), Some("config"), "No values: the package uses the toolkit's own.")}
            </details>
        </section>
        <section class="group" data-feature="intune">
            <h3>"Company Portal" <span class="inherit">"Intune"</span></h3>
            <div class="grid">
                {text_opt("Information URL", "portal.information_url", |p| p.portal.information_url.clone(), |p, v| p.portal.information_url = v)}
                {text("Categories", "portal.categories", |p| p.portal.categories.join(", "), |p, v| {
                    p.portal.categories = v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
                })}
                {area_opt("Notes", "portal.notes", |p| p.portal.notes.clone(), |p, v| p.portal.notes = v)}
            </div>
        </section>
    }
}
