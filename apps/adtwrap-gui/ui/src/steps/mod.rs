//! The numbered step rail and the step panels.

mod actions;
mod behaviour;
mod build;
mod detection;
mod docs;
mod general;
mod per_user;
mod publish;
mod source;
mod upgrade;

use adtwrap_types::Severity;
use leptos::prelude::*;

use crate::menu::{self, Item};
use crate::state::{Step, View, ctx};

#[component]
pub fn Rail() -> impl IntoView {
    let c = ctx();
    let dot = move |s: Step| {
        c.preview.with(|p| {
            let Some(p) = p else { return "dot" };
            let mine = p.diagnostics.iter().filter(|d| s.owns(&d.location));
            let mut class = "dot ok";
            for d in mine {
                if d.severity == Severity::Error {
                    return "dot err";
                }
                class = "dot warn";
            }
            if matches!(s, Step::Documentation | Step::Build | Step::Publish) {
                "dot"
            } else {
                class
            }
        })
    };
    let rail_menu = move |ev: leptos::ev::MouseEvent| {
        let editable = !c.read_only();
        let idle = !c.building.get_untracked();
        let folder = c.project_dir().map(|d| {
            d.rsplit_once('\\')
                .map_or(d.clone(), |(p, _)| p.to_string())
        });
        menu::show(
            &ev,
            vec![
                Item::new("Validate", move || c.validate()),
                Item::when(editable && idle, "Build", move || c.build()),
                Item::new("Test in Windows Sandbox…", move || {
                    c.step.set(Step::Build)
                }),
                Item::when(editable, "Save", move || {
                    leptos::task::spawn_local(async move { c.save_now().await })
                }),
                Item::Line,
                match folder {
                    Some(f) => Item::new("Show in Explorer", move || {
                        let p = f.clone();
                        leptos::task::spawn_local(async move {
                            if let Err(e) = crate::api::run(
                                "show_in_explorer",
                                serde_json::json!({ "path": p }),
                            )
                            .await
                            {
                                c.say(e)
                            }
                        });
                    }),
                    None => Item::off("Show in Explorer"),
                },
                Item::new("Close package", move || {
                    leptos::task::spawn_local(async move { c.close_package().await });
                    c.view.set(View::Start);
                }),
            ],
        );
    };
    view! {
        <nav class="rail" role="tablist" aria-label="Steps" on:contextmenu=rail_menu>
            <h4>"Package"</h4>
            {Step::ALL.iter().enumerate().map(|(i, s)| {
                let s = *s;
                view! {
                    <button class="step" role="tab" type="button" data-feature=(s == Step::Publish).then_some("publish")
                        aria-selected=move || (c.step.get() == s).to_string()
                        on:click=move |_| { c.step.set(s); c.span.set(match s { Step::General => Some("session".into()), Step::Behaviour => Some("behaviour".into()), _ => None }); }>
                        <span class="idx">{format!("{:02}", i + 1)}</span>
                        <span>{s.title()}</span>
                        <span class=move || dot(s)></span>
                    </button>
                }
            }).collect_view()}
        </nav>
    }
}

#[component]
pub fn StepPanel() -> impl IntoView {
    let c = ctx();
    move || match c.step.get() {
        Step::General => general::view().into_any(),
        Step::Source => source::view().into_any(),
        Step::Actions => actions::view().into_any(),
        Step::Detection => detection::view().into_any(),
        Step::Upgrade => upgrade::view().into_any(),
        Step::Behaviour => behaviour::behaviour().into_any(),
        Step::PerUser => per_user::view().into_any(),
        Step::Configuration => behaviour::configuration().into_any(),
        Step::Documentation => docs::view().into_any(),
        Step::Build => build::view().into_any(),
        Step::Publish => publish::view().into_any(),
    }
}

/// The panel heading every step starts with.
pub fn head(title: &'static str, lede: &'static str) -> impl IntoView {
    view! {
        <div class="panel-head"><h2>{title}</h2></div>
        <p class="lede">{lede}</p>
    }
}

/// Diagnostics for one step, listed under its heading.
pub fn diagnostics(step: Step) -> impl IntoView {
    let c = ctx();
    move || {
        let list: Vec<_> = c.preview.with(|p| {
            p.iter()
                .flat_map(|p| p.diagnostics.iter())
                .filter(|d| step.owns(&d.location))
                .cloned()
                .collect()
        });
        (!list.is_empty()).then(|| {
            view! {
                <section class="group">
                    <h3>"Problems"</h3>
                    <ul class="diag-list">
                        {list.into_iter().map(|d| {
                            let (class, word) = if d.severity == Severity::Error { ("badge warn", "error") } else { ("badge", "warning") };
                            view! { <li><span class=class>{word}</span><span>{d.message}</span><span class="loc">{d.location}</span></li> }
                        }).collect_view()}
                    </ul>
                </section>
            }
        })
    }
}
