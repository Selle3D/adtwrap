//! 2 Source: the package's files and what was read from the installer.

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::{diagnostics, head};
use crate::api;
use crate::state::{Step, ctx};

pub fn view() -> impl IntoView {
    let c = ctx();
    c.span.set(None);
    // Copying a large installer to a share takes a while; one import at a time.
    let importing = RwSignal::new(false);
    let import = move |_| {
        let Some(dir) = c.project_dir() else { return };
        importing.set(true);
        spawn_local(async move {
            let Ok(Some(path)) =
                api::call::<Option<String>>("pick_file", json!({ "kind": "installer" })).await
            else {
                importing.try_set(false);
                return;
            };
            // Save what is pending first: the import rewrites the project file.
            c.save_now().await;
            let name = c.package_name();
            let r = api::call::<Vec<String>>(
                "import_installer",
                json!({ "project_dir": dir.clone(), "installer": path.clone() }),
            )
            .await;
            importing.try_set(false);
            match r {
                Ok(changes) => {
                    c.note(format!(
                        "Imported {} into {name}: {}",
                        super::file_name(&path),
                        changes.join("; ")
                    ));
                    if c.project_dir().as_deref() == Some(dir.as_str()) {
                        c.reload();
                    }
                }
                Err(e) => c.fail(e),
            }
        });
    };
    let show = move |sub: &'static str| {
        move |_| {
            let Some(dir) = c.project_dir() else { return };
            spawn_local(async move {
                if let Err(e) = api::run(
                    "show_in_explorer",
                    json!({ "path": format!("{dir}\\{sub}") }),
                )
                .await
                {
                    c.fail(e);
                }
            });
        }
    };
    let files = move || {
        let list = c
            .open
            .with(|o| o.as_ref().map(|o| o.files.clone()).unwrap_or_default());
        if list.is_empty() {
            view! { <p class="note">"Files and SupportFiles are empty. Import the installer, or copy files into the folders."</p> }.into_any()
        } else {
            view! { <ul class="mono" style="margin:0;padding-left:18px">{list.into_iter().map(|f| view! { <li>{f}</li> }).collect_view()}</ul> }.into_any()
        }
    };
    let source = move || {
        c.project.with(|p| {
            p.as_ref().and_then(|p| p.source.clone()).map(|s| {
                let row = |k: &'static str, v: Option<String>| {
                    v.map(|v| view! { <dt>{k}</dt><dd class="mono">{v}</dd> })
                };
                view! {
                    <dl class="kv">
                        <dt>"File"</dt><dd class="mono">{s.file.clone()}</dd>
                        {row("Framework", s.framework.clone())}
                        {row("Product code", s.product_code.clone())}
                        {row("Upgrade code", s.upgrade_code.clone())}
                        {row("Product version", s.product_version.clone())}
                        {row("Signed by", s.signer.clone())}
                        {row("SHA-256", s.sha256.clone())}
                    </dl>
                }
                .into_any()
            })
        })
    };
    // The shortcuts the MSI creates, read from its Shortcut table on import.
    let shortcuts = move || {
        let list = c.project.with(|p| {
            p.as_ref()
                .and_then(|p| p.source.as_ref())
                .map(|s| s.shortcuts.clone())
                .unwrap_or_default()
        });
        if list.is_empty() {
            return None;
        }
        let advertised = list.iter().filter(|s| s.advertised).count();
        let desktop = list.iter().any(|s| s.location == "Desktop");
        let rows = list
            .into_iter()
            .map(|s| {
                view! {
                    <tr>
                        <td>{s.name}</td>
                        <td class="mono">{s.location}</td>
                        <td class="mono">{s.target}</td>
                        <td>{if s.advertised { "Yes" } else { "No" }}</td>
                    </tr>
                }
            })
            .collect_view();
        Some(view! {
            <section class="group">
                <h3>"Shortcuts"</h3>
                <p class="note">"The shortcuts the MSI creates."</p>
                <div class="tablewrap"><table class="list">
                    <thead><tr><th>"Name"</th><th>"Location"</th><th>"Starts"</th><th>"Advertised"</th></tr></thead>
                    <tbody>{rows}</tbody>
                </table></div>
                {(advertised > 0).then(|| view! {
                    <p class="note">"Advertised shortcuts check the MSI's feature when started and can start a Windows Installer repair as the user. "
                        <code>"DISABLEADVTSHORTCUTS=1"</code>" in the install's AdditionalArgumentList makes them ordinary shortcuts."</p>
                })}
                {desktop.then(|| view! {
                    <p class="note">"The MSI puts a shortcut on the public desktop. The snippet \"Remove a public desktop shortcut\" removes it after the install."</p>
                })}
            </section>
        })
    };
    // The file types the MSI registers, read from its Extension and Registry tables.
    let file_types = move || {
        let list = c.project.with(|p| {
            p.as_ref()
                .and_then(|p| p.source.as_ref())
                .map(|s| s.file_types.clone())
                .unwrap_or_default()
        });
        if list.is_empty() {
            return None;
        }
        let advertised = list.iter().any(|f| f.advertised);
        let rows = list
            .into_iter()
            .map(|f| {
                view! {
                    <tr>
                        <td class="mono">{f.extension}</td>
                        <td class="mono">{f.prog_id}</td>
                        <td class="mono">{f.opens_with}</td>
                        <td>{if f.advertised { "Yes" } else { "No" }}</td>
                    </tr>
                }
            })
            .collect_view();
        Some(view! {
            <section class="group">
                <h3>"File types"</h3>
                <p class="note">"The file types the MSI registers. The steps under File types register others, or set default apps with a policy file."</p>
                <div class="tablewrap"><table class="list">
                    <thead><tr><th>"Extension"</th><th>"ProgID"</th><th>"Opens with"</th><th>"Advertised"</th></tr></thead>
                    <tbody>{rows}</tbody>
                </table></div>
                {advertised.then(|| view! {
                    <p class="note">"Opening a file of an advertised type checks the MSI's feature and can start a Windows Installer repair as the user."</p>
                })}
            </section>
        })
    };
    view! {
        {head("Source", "The installer and everything else the package carries. Files land in the package's Files folder, SupportFiles next to it.")}
        {diagnostics(Step::Source)}
        <section class="group">
            <h3>"Files"</h3>
            {files}
            <div class="row-actions">
                <button class="btn" type="button" prop:disabled=move || c.read_only() || importing.get() on:click=import>
                    {move || if importing.get() { "Importing…" } else { "Import installer…" }}</button>
                <button class="btn" type="button" on:click=show("Files")>"Open Files folder"</button>
                <button class="btn" type="button" on:click=show("SupportFiles")>"Open SupportFiles folder"</button>
            </div>
        </section>
        <section class="group">
            <h3>"Installer"</h3>
            {move || source().unwrap_or_else(|| view! { <p class="note">"No installer has been read into this package."</p> }.into_any())}
        </section>
        {shortcuts}
        {file_types}
    }
}
