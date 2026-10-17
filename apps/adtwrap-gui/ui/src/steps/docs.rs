//! 7 Documentation: NOTES.md for the next packager, and the package's documents.

use std::time::Duration;

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::head;
use crate::api;
use crate::md;
use crate::state::{Modal, ctx};

pub fn view() -> impl IntoView {
    let c = ctx();
    c.span.set(None);
    let notes = RwSignal::new(
        c.open
            .with_untracked(|o| o.as_ref().map(|o| o.notes.clone()).unwrap_or_default()),
    );
    let state = RwSignal::new("saved");
    let generation = StoredValue::new(0u64);
    let save = move |text: String| {
        let n = generation.get_value() + 1;
        generation.set_value(n);
        state.set("saving…");
        set_timeout(
            move || {
                if generation.get_value() != n {
                    return;
                }
                let Some(dir) = c.project_dir() else { return };
                spawn_local(async move {
                    match api::run(
                        "notes_save",
                        json!({ "project_dir": dir, "text": text.clone() }),
                    )
                    .await
                    {
                        Ok(()) => {
                            state.set("saved");
                            c.open.update(|o| {
                                if let Some(o) = o {
                                    o.notes = text
                                }
                            });
                        }
                        Err(e) => {
                            state.set("not saved");
                            c.say(e);
                        }
                    }
                });
            },
            Duration::from_millis(600),
        );
    };
    let docs = move || {
        c.open.with(|o| {
            o.as_ref().map(|o| {
                o.documentation.iter().filter(|d| !d.ends_with('\\')).map(|d| {
                    let path = format!("{}\\{d}", o.documentation_dir);
                    let name = d.clone();
                    view! { <li><button type="button" class="linkbtn" on:click=move |_| c.modal.set(Modal::Doc(path.clone()))>{name}</button></li> }
                }).collect_view()
            })
        })
    };
    let show_docs = move |_| {
        let Some(dir) = c
            .open
            .with_untracked(|o| o.as_ref().map(|o| o.documentation_dir.clone()))
        else {
            return;
        };
        spawn_local(async move {
            if let Err(e) = api::run("show_in_explorer", json!({ "path": dir })).await {
                c.say(e);
            }
        });
    };
    let stop_links = |ev: leptos::ev::MouseEvent| ev.prevent_default();
    view! {
        {head("Documentation", "Write down what the next packager needs: quirks, decisions, test results and a handover for the next version. NOTES.md is carried into every new version.")}
        <section class="group">
            <h3>"NOTES.md"<span class="spacer"></span><span class="save-state">{move || state.get()}</span></h3>
            <div class="split">
                <textarea class="md-src" spellcheck="true" aria-label="NOTES.md"
                    prop:value=notes prop:readOnly=move || c.read_only()
                    on:input=move |ev| { let v = event_target_value(&ev); notes.set(v.clone()); save(v) }></textarea>
                <div class="md-out" on:click=stop_links inner_html=move || md::to_html(&notes.get())></div>
            </div>
        </section>
        <section class="group">
            <h3>"Documentation folder"</h3>
            <ul>{docs}</ul>
            <div class="row-actions"><button class="btn small" type="button" on:click=show_docs>"Show in Explorer"</button></div>
            <p class="note">"PACKAGING-REPORT.md, README-DEPLOY.md and the changelog are written at every build. Screenshots and other files you put in the folder are listed here."</p>
        </section>
        {move || c.open.with(|o| o.as_ref().and_then(|o| o.changelog.clone())).map(|log| view! {
            <section class="group">
                <h3>"Changelog"</h3>
                <div class="md-out" on:click=stop_links inner_html=md::to_html(&log)></div>
            </section>
        })}
    }
}
