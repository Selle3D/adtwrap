//! The numbered step rail and the eight step panels.

mod actions;
mod behaviour;
mod build;
mod detection;
mod docs;
mod general;
mod source;

use adtwrap_types::Severity;
use leptos::prelude::*;

use crate::state::{Step, ctx};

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
            if matches!(s, Step::Documentation | Step::Build) {
                "dot"
            } else {
                class
            }
        })
    };
    view! {
        <nav class="rail" role="tablist" aria-label="Steps">
            <h4>"Package"</h4>
            {Step::ALL.iter().enumerate().map(|(i, s)| {
                let s = *s;
                view! {
                    <button class="step" role="tab" type="button"
                        aria-selected=move || (c.step.get() == s).to_string()
                        on:click=move |_| { c.step.set(s); c.span.set(match s { Step::General => Some("session".into()), Step::Behaviour => Some("behaviour".into()), _ => None }); }>
                        <span class="idx">{format!("{:02}", i + 1)}</span>
                        <span>{s.title()}</span>
                        <span class=move || dot(s)></span>
                    </button>
                }
            }).collect_view()}
            <h4>"Later"</h4>
            <button class="step later" type="button" disabled>"Upgrade"</button>
            <button class="step later" type="button" disabled>"Signing"</button>
            <button class="step later" type="button" disabled data-feature="publish">"Publish"</button>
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
        Step::Behaviour => behaviour::behaviour().into_any(),
        Step::Configuration => behaviour::configuration().into_any(),
        Step::Documentation => docs::view().into_any(),
        Step::Build => build::view().into_any(),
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
