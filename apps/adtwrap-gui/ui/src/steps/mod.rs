//! The numbered step rail and the step panels.

mod actions;
mod behaviour;
mod build;
mod detection;
mod docs;
mod general;
mod per_user;
mod prereqs;
mod publish;
mod source;
mod test;
mod upgrade;

use adtwrap_types::{Diagnostic, Severity};
use leptos::prelude::*;

use crate::menu::{self, Item};
use crate::state::{Ctx, Step, View, ctx};

pub(crate) use behaviour::{
    SECTIONS as CONFIG_SECTIONS, shown as config_shown, typed as config_typed,
};
pub use build::side_pane as build_side_pane;
pub use per_user::{apply_every_user, file_name};
pub use publish::side_pane as publish_side_pane;
pub(crate) use test::{CHECKS as TEST_CHECKS, SEQUENCES as TEST_SEQUENCES};
pub use test::{
    Outcome, cycle, outcome, side_pane as test_side_pane, summary as test_summary, test_options,
};

/// The dot after a step on the rail and what it means: the step's problems, or for the
/// last steps the state of the build, the test and publishing.
fn dot(c: Ctx, s: Step) -> (&'static str, String) {
    if s == Step::Publish {
        return publish::rail_state(c);
    }
    let (class, text) = dot_of(c, s);
    (class, text.to_string())
}

fn dot_of(c: Ctx, s: Step) -> (&'static str, &'static str) {
    match s {
        Step::Build => {
            if c.building.get() {
                return ("dot", "Building…");
            }
            if c.build_result.with(|r| matches!(r, Some(Err(_)))) {
                return ("dot err", "The last build failed");
            }
            let current = c.built.with(|b| {
                b.as_ref()
                    .map(|b| c.project.with(|p| p.as_ref() == Some(b)))
            });
            match current {
                Some(true) => ("dot ok", "Built; up to date"),
                Some(false) => ("dot warn", "Changed since the last build"),
                None => ("dot", "Not built in this session"),
            }
        }
        Step::Test => match c
            .test_info
            .with(|i| i.as_ref().and_then(|i| outcome(&i.runs)))
        {
            Some(Outcome::Passed) => ("dot ok", "The last test passed"),
            Some(Outcome::LeftBehind) => ("dot warn", "The last test left something behind"),
            Some(Outcome::Failed) => ("dot err", "The last test failed"),
            None => ("dot", "Not tested yet"),
        },
        Step::Documentation | Step::Publish => ("dot", ""),
        _ => c.preview.with(|p| {
            let Some(p) = p else { return ("dot", "") };
            let mut found = ("dot ok", "No problems");
            for d in p.diagnostics.iter().filter(|d| s.owns(&d.location)) {
                if d.severity == Severity::Error {
                    return ("dot err", "Has errors");
                }
                found = ("dot warn", "Has warnings");
            }
            found
        }),
    }
}

/// What can be done with the package open: the rail's and the title bar chip's menu.
pub fn package_menu(c: Ctx) -> Vec<Item> {
    let editable = !c.read_only();
    let idle = !c.building.get_untracked() && !c.test_running.get_untracked();
    let (undo, redo) = c.undo_depth.get_untracked();
    let folder = c.project_dir().map(|d| {
        d.rsplit_once('\\')
            .map_or(d.clone(), |(p, _)| p.to_string())
    });
    vec![
        Item::when(editable && undo > 0, "Undo (Ctrl+Z)", move || c.undo()),
        Item::when(editable && redo > 0, "Redo (Ctrl+Y)", move || c.redo()),
        Item::Line,
        Item::new("Validate", move || c.validate()),
        Item::when(editable && idle, "Build (Ctrl+B)", move || {
            c.view.set(View::Editor);
            c.build()
        }),
        Item::when(
            editable && idle,
            "Build and test (Ctrl+Shift+B)",
            move || {
                c.view.set(View::Editor);
                c.build_and_test()
            },
        ),
        Item::when(editable && idle, "Run test in Windows Sandbox", move || {
            c.view.set(View::Editor);
            c.test(true)
        }),
        Item::when(editable, "Save (Ctrl+S)", move || c.save_all()),
        Item::Line,
        Item::new("New version…", move || c.new_version()),
        match folder {
            Some(f) => Item::new("Show in Explorer", move || {
                let p = f.clone();
                leptos::task::spawn_local(async move {
                    if let Err(e) =
                        crate::api::run("show_in_explorer", serde_json::json!({ "path": p })).await
                    {
                        c.say(e)
                    }
                });
            }),
            None => Item::off("Show in Explorer"),
        },
        match c.project_dir() {
            Some(d) => Item::new("Copy path", move || {
                menu::copy(d.clone());
                c.say(format!("Copied {d}"));
            }),
            None => Item::off("Copy path"),
        },
        Item::new("Copy name", move || {
            let name = c.package_name();
            menu::copy(name.clone());
            c.say(format!("Copied {name}"));
        }),
        Item::Line,
        Item::new("Close package", move || {
            leptos::task::spawn_local(async move {
                c.close_package().await;
            });
            c.view.set(View::Start);
        }),
    ]
}

/// Whether the package installs for the signed-in user, where Per user does not apply.
pub fn as_user(c: Ctx) -> bool {
    c.project.with(|p| {
        p.as_ref()
            .is_some_and(|p| p.deployment.install_as == adtwrap_types::InstallAs::User)
    })
}

#[component]
pub fn Rail() -> impl IntoView {
    let c = ctx();
    let rail_menu = move |ev: leptos::ev::MouseEvent| menu::show(&ev, package_menu(c));
    let step_button = move |s: Step| {
        let state = Memo::new(move |_| dot(c, s));
        let n = s.number();
        let key = if n <= 9 {
            format!("{} (Ctrl+{n})", s.title())
        } else {
            s.title().to_string()
        };
        // Per user does nothing for a package that installs as the user.
        let dim = move || s == Step::PerUser && as_user(c);
        let title = move || {
            if dim() {
                format!("{key}: does not apply while Install for is The signed-in user")
            } else {
                key.clone()
            }
        };
        view! {
            <button class="step" class:dim=dim role="tab" type="button" data-feature=(s == Step::Publish).then_some("publish")
                id=format!("step-{}", s.key()) aria-controls="step-panel"
                tabindex=move || if c.step.get() == s { "0" } else { "-1" }
                aria-selected=move || (c.step.get() == s).to_string() title=title
                on:click=move |_| { c.step.set(s); c.span.set(match s { Step::General => Some("session".into()), Step::Behaviour => Some("behaviour".into()), _ => None }); }>
                <span class="idx">{format!("{:02}", s.number())}</span>
                <span>{s.title()}</span>
                {move || { let (class, text) = state.get(); crate::widgets::state_mark(class, text) }}
            </button>
        }
    };
    view! {
        <nav class="rail" role="tablist" aria-label="Steps" aria-orientation="vertical" on:contextmenu=rail_menu
            on:keydown=move |ev| menu::tab_keys(&ev)>
            {Step::GROUPS.iter().map(|(name, steps)| view! {
                <h4>{*name}</h4>
                {steps.iter().map(|s| step_button(*s)).collect_view()}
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
        Step::Build => build::view().into_any(),
        Step::Test => test::view().into_any(),
        Step::Documentation => docs::view().into_any(),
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
                    {diag_list(list)}
                </section>
            }
        })
    }
}

/// How many problems a list shows before "Show all".
const DIAG_SHORT: usize = 5;

/// Problems as a list, errors first; a row goes to the field it is about. A long list
/// shows its first few until "Show all", so it does not push the step's fields far down.
pub fn diag_list(mut list: Vec<Diagnostic>) -> impl IntoView {
    let c = ctx();
    list.sort_by_key(|d| d.severity != Severity::Error);
    let total = list.len();
    let long = total > DIAG_SHORT + 1;
    let all = RwSignal::new(false);
    let rows = list.into_iter().enumerate().map(move |(i, d)| {
        let hidden = move || long && i >= DIAG_SHORT && !all.get();
        (hidden, d)
    });
    view! {
        <ul class="diag-list">
            {rows.map(|(hidden, d)| {
                let (class, word) = if d.severity == Severity::Error { ("badge err", "error") } else { ("badge warn", "warning") };
                let at = d.location.clone();
                let title = format!("Show {} ({})", d.location, Step::owning(&d.location).title());
                view! {
                    <li hidden=hidden><button type="button" class="diag-row" title=title on:click=move |_| c.jump(&at)>
                        <span class=class>{word}</span><span>{d.message}</span><span class="loc">{d.location}</span>
                    </button></li>
                }
            }).collect_view()}
            {long.then(|| view! {
                <li><button type="button" class="linkbtn" aria-expanded=move || all.get().to_string()
                    on:click=move |_| all.update(|a| *a = !*a)>
                    {move || if all.get() { "Show fewer".to_string() } else { format!("Show all {total} problems") }}</button></li>
            })}
        </ul>
    }
}
