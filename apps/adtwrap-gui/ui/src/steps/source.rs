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
    let import = move |_| {
        let Some(dir) = c.project_dir() else { return };
        spawn_local(async move {
            let Ok(Some(path)) =
                api::call::<Option<String>>("pick_file", json!({ "kind": "installer" })).await
            else {
                return;
            };
            // Save what is pending first: the import rewrites the project file.
            c.save_now().await;
            match api::call::<Vec<String>>(
                "import_installer",
                json!({ "project_dir": dir, "installer": path.clone() }),
            )
            .await
            {
                Ok(changes) => {
                    c.note(format!(
                        "Imported {} into {}: {}",
                        super::file_name(&path),
                        c.package_name(),
                        changes.join("; ")
                    ));
                    c.reload();
                }
                Err(e) => c.say(e),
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
                    c.say(e);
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
    view! {
        {head("Source", "The installer and everything else the package carries. Files land in the package's Files folder, SupportFiles next to it.")}
        {diagnostics(Step::Source)}
        <section class="group">
            <h3>"Files"</h3>
            {files}
            <div class="row-actions">
                <button class="btn" type="button" prop:disabled=move || c.read_only() on:click=import>"Import installer…"</button>
                <button class="btn" type="button" on:click=show("Files")>"Open Files folder"</button>
                <button class="btn" type="button" on:click=show("SupportFiles")>"Open SupportFiles folder"</button>
            </div>
        </section>
        <section class="group">
            <h3>"Installer"</h3>
            {move || source().unwrap_or_else(|| view! { <p class="note">"No installer has been read into this package."</p> }.into_any())}
        </section>
    }
}
