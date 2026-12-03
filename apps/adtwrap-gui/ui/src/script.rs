//! The live preview: what a build would write, a tab per file. In the script the lines of
//! the selected part are marked.

use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::files;
use crate::state::{Ctx, Refresh, ctx};

/// The script's file name, on its tab.
const SCRIPT_NAME: &str = "Invoke-AppDeployToolkit.ps1";

/// Colours one line of PowerShell well enough to read: comments, strings, variables and
/// PSADT command names. Not a parser; the text itself is never changed.
fn colour(line: &str) -> AnyView {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') || trimmed.starts_with("<#") {
        let class = if trimmed.starts_with("##") {
            "mark"
        } else {
            "ps-cmt"
        };
        return view! { <span class=class>{line.to_string()}</span> }.into_any();
    }
    let mut parts: Vec<AnyView> = Vec::new();
    let mut plain = String::new();
    let mut chars = line.char_indices().peekable();
    let flush = |plain: &mut String, parts: &mut Vec<AnyView>| {
        if !plain.is_empty() {
            parts.push(std::mem::take(plain).into_any());
        }
    };
    while let Some((i, ch)) = chars.next() {
        match ch {
            '\'' | '"' => {
                flush(&mut plain, &mut parts);
                let mut s = ch.to_string();
                for (_, c) in chars.by_ref() {
                    s.push(c);
                    if c == ch {
                        break;
                    }
                }
                parts.push(view! { <span class="ps-str">{s}</span> }.into_any());
            }
            '$' => {
                flush(&mut plain, &mut parts);
                let mut s = String::from("$");
                while let Some((_, c)) = chars.peek() {
                    if c.is_alphanumeric() || *c == '_' || *c == ':' {
                        s.push(*c);
                        chars.next();
                    } else {
                        break;
                    }
                }
                parts.push(view! { <span class="ps-var">{s}</span> }.into_any());
            }
            c if c.is_ascii_uppercase()
                && line[i..].contains("-ADT")
                && (i == 0 || !line.as_bytes()[i - 1].is_ascii_alphanumeric()) =>
            {
                let word: String = line[i..]
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '-')
                    .collect();
                if word.contains("-ADT") {
                    flush(&mut plain, &mut parts);
                    for _ in 1..word.chars().count() {
                        chars.next();
                    }
                    parts.push(view! { <span class="ps-kw">{word}</span> }.into_any());
                } else {
                    plain.push(c);
                }
            }
            c => plain.push(c),
        }
    }
    flush(&mut plain, &mut parts);
    parts.into_any()
}

/// Brings lines `first..=last` of the pane into view when they are not fully visible:
/// centred, or at the top when taller than the pane. Only the pane scrolls; focus stays.
/// Returns false when the lines are not rendered.
fn reveal(pre: &web_sys::HtmlElement, first: usize, last: usize) -> bool {
    // The pane is hidden (offset_parent is None): nothing to scroll.
    if pre.offset_parent().is_none() {
        return false;
    }
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return false;
    };
    let line = |n: usize| doc.get_element_by_id(&format!("L{n}"));
    let (Some(a), Some(b)) = (line(first), line(last).or_else(|| line(first))) else {
        return false;
    };
    let pane = pre.get_bounding_client_rect();
    let scroll = f64::from(pre.scroll_top());
    let origin = pane.top() + f64::from(pre.client_top()) - scroll;
    let top = a.get_bounding_client_rect().top() - origin;
    let bottom = b.get_bounding_client_rect().bottom() - origin;
    let height = f64::from(pre.client_height());
    if top >= scroll && bottom <= scroll + height {
        return true;
    }
    let target = if bottom - top >= height {
        top
    } else {
        top - (height - (bottom - top)) / 2.0
    };
    let target = target.max(0.0).round();
    if reduced_motion() {
        pre.set_scroll_top(target as i32);
    } else {
        // Smooth for this jump only; the pane's own scrolling is left as it is.
        let opts = web_sys::ScrollToOptions::new();
        opts.set_top(target);
        opts.set_behavior(web_sys::ScrollBehavior::Smooth);
        pre.scroll_to_with_scroll_to_options(&opts);
    }
    true
}

fn reduced_motion() -> bool {
    web_sys::window()
        .and_then(|w| {
            w.match_media("(prefers-reduced-motion: reduce)")
                .ok()
                .flatten()
        })
        .is_some_and(|m| m.matches())
}

/// Brings the selected part of the script into view. False when it cannot be shown yet:
/// not rendered, or another file is shown.
fn reveal_span(c: Ctx, pre: &web_sys::HtmlElement, span: &str) -> bool {
    if c.shown_untracked() != files::SCRIPT {
        return false;
    }
    let lines = c.preview.try_with_untracked(|p| {
        p.as_ref()?
            .script
            .as_ref()?
            .spans
            .iter()
            .find(|s| s.id == span)
            .map(|s| (s.start, s.end))
    });
    match lines.flatten() {
        Some((start, end)) => reveal(pre, start, end),
        None => false,
    }
}

const FLASH_CLASSES: [&str; 3] = ["flash", "gone-above", "gone-below"];

/// Puts the mark of the last refresh on the rendered lines (taking off the one before),
/// and brings the changed lines into view. Runs after the render, in an animation frame.
fn apply_flash(c: Ctx, pre: NodeRef<html::Pre>, want_span: StoredValue<Option<String>>) {
    let Some(Some(pre)) = pre.try_get_untracked() else {
        return;
    };
    let pre: &web_sys::HtmlElement = &pre;
    if let Ok(marked) = pre.query_selector_all(".flash, .gone-above, .gone-below") {
        for i in 0..marked.length() {
            if let Some(el) = marked
                .item(i)
                .and_then(|n| n.dyn_into::<web_sys::Element>().ok())
            {
                for class in FLASH_CLASSES {
                    let _ = el.class_list().remove_1(class);
                }
            }
        }
    }
    let Some(flash) = c.flash.try_with_value(|f| f.clone()) else {
        return;
    };
    let role = c.shown_untracked();
    let hunks = flash.hunks(&role);
    if hunks.is_empty() {
        // A part was selected before its lines were there: show it now.
        if let Some(Some(span)) = want_span.try_get_value()
            && reveal_span(c, pre, &span)
        {
            want_span.try_set_value(None);
        }
        return;
    }
    // The change is what to look at now.
    want_span.try_set_value(None);
    let total = c
        .preview
        .try_with_untracked(|p| {
            p.as_ref()
                .and_then(|p| p.file(&role))
                .map_or(0, |(text, _)| text.lines().count())
        })
        .unwrap_or(0);
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    if total == 0 {
        return;
    }
    let mark = |n: usize, class: &str| {
        if let Some(el) = doc.get_element_by_id(&format!("L{n}")) {
            let _ = el.class_list().add_1(class);
        }
    };
    let (mut first, mut last) = (usize::MAX, 0);
    for h in hunks {
        let (a, b) = if h.deleted_only {
            // A thin line where the removed lines were.
            if h.new_start > total {
                mark(total, "gone-below");
                (total, total)
            } else {
                mark(h.new_start, "gone-above");
                (h.new_start, h.new_start)
            }
        } else {
            let end = h.new_end.min(total);
            for n in h.new_start..=end {
                mark(n, "flash");
            }
            (h.new_start, end)
        };
        first = first.min(a);
        last = last.max(b);
    }
    if first <= last {
        reveal(pre, first, last);
    }
}

/// The pane beside the step: the live preview, or on a step with a pane of its own (Test,
/// Publish) that pane, with the preview as one of its tabs.
#[component]
pub fn SidePane() -> impl IntoView {
    use crate::state::Step;
    let c = ctx();
    // Rebuilt only when a step with a pane of its own comes or goes, not on every step.
    let own = Memo::new(move |_| match c.step.get() {
        s @ (Step::Build | Step::Test | Step::Publish) => Some(s),
        _ => None,
    });
    move || match own.get() {
        Some(Step::Build) => crate::steps::build_side_pane().into_any(),
        Some(Step::Test) => crate::steps::test_side_pane().into_any(),
        Some(_) => crate::steps::publish_side_pane().into_any(),
        None => view! { <ScriptPane /> }.into_any(),
    }
}

/// A tab over a step's own pane: what it shows, its name, and whether something it
/// follows is running now (a dot on the tab).
pub type PaneTab<T> = (T, &'static str, Option<Signal<bool>>);

/// A step's own pane: tabs over `body`, which renders the tab chosen in `pane`.
pub fn pane_frame<T>(
    label: &'static str,
    pane: RwSignal<T>,
    tabs: Vec<PaneTab<T>>,
    body: impl Fn(T) -> AnyView + Send + Sync + 'static,
) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    let tab = move |(which, name, live): PaneTab<T>| {
        view! {
            <button type="button" role="tab" aria-selected=move || (pane.get() == which).to_string()
                on:click=move |_| pane.set(which)>
                {name}
                {live.map(|on| view! { <span class="live-dot" hidden=move || !on.get() title="Running now"></span> })}
            </button>
        }
    };
    view! {
        <aside class="side" aria-label=label>
            <header class="side-tabs" role="tablist" aria-label=label>
                {tabs.into_iter().map(tab).collect_view()}
            </header>
            {move || body(pane.get())}
        </aside>
    }
}

#[component]
pub fn ScriptPane() -> impl IntoView {
    let c = ctx();
    let pre = NodeRef::<html::Pre>::new();
    // A selected part whose lines were not rendered yet; shown with the next preview.
    let want_span = StoredValue::new(None::<String>);
    // Only the script has parts to select.
    let marked = move || {
        let span = c.span.get()?;
        c.preview.with(|p| {
            p.as_ref()?
                .script
                .as_ref()?
                .spans
                .iter()
                .find(|s| s.id == span)
                .map(|s| (s.start, s.end))
        })
    };

    // Bring the selected part into view when the selection changes, and only then: a
    // preview that follows an edit must not pull the pane back to it.
    Effect::new(move |prev: Option<Option<String>>| {
        let span = c.span.get();
        if prev.as_ref() != Some(&span)
            && let Some(id) = span.clone()
        {
            request_animation_frame(move || {
                let shown = pre
                    .try_get_untracked()
                    .flatten()
                    .is_some_and(|el| reveal_span(c, &el, &id));
                want_span.try_set_value((!shown).then_some(id));
            });
        }
        span
    });

    // Mark what the last refresh changed, once the new lines are rendered.
    Effect::new(move |_| {
        c.flash_tick.track();
        request_animation_frame(move || apply_flash(c, pre, want_span));
    });

    let fetching = RwSignal::new(false);
    let fetch = move |_| {
        fetching.set(true);
        leptos::task::spawn_local(async move {
            match crate::api::call::<String>("acquire_toolkit", crate::api::None {}).await {
                Ok(m) => {
                    c.say(m);
                    c.refresh_preview(Refresh::Open).await;
                }
                Err(e) => c.say(e),
            }
            fetching.try_set(false);
        });
    };
    // A selected part waiting for the script: show it when you come back to the script.
    Effect::new(move |prev: Option<String>| {
        let role = c.shown();
        if prev.is_some_and(|p| p != role) {
            request_animation_frame(move || {
                if let Some(Some(el)) = pre.try_get_untracked()
                    && let Some(Some(span)) = want_span.try_get_value()
                    && reveal_span(c, &el, &span)
                {
                    want_span.try_set_value(None);
                }
            });
        }
        role
    });

    let script_body = move |p: &crate::dto::Preview| {
        match &p.script {
        None => view! {
            <div class="placeholder">
                <span>{p.note.clone()}</span>
                <button class="btn small" type="button" prop:disabled=move || fetching.get() on:click=fetch>
                    {move || if fetching.get() { "Fetching…" } else { "Fetch the toolkit now" }}
                </button>
            </div>
        }
        .into_any(),
        Some(s) => {
            let m = marked();
            s.text
                .lines()
                .enumerate()
                .map(|(i, l)| {
                    let n = i + 1;
                    let hl = m.is_some_and(|(a, b)| n >= a && n <= b);
                    view! {
                        <div class="l" class:hl=hl id=format!("L{n}")><i>{n}</i><span>{colour(l)}</span></div>
                    }
                })
                .collect_view()
                .into_any()
        }
    }
    };
    let body = move || {
        let role = c.shown();
        c.preview.with(|p| match p {
            None => view! { <div class="placeholder">"Rendering…"</div> }.into_any(),
            Some(p) if role == files::SCRIPT => script_body(p),
            Some(p) => match p.files.iter().find(|f| f.role == role) {
                None => script_body(p),
                Some(f) => {
                    let powershell = files::is_powershell(&f.name);
                    f.text
                        .lines()
                        .enumerate()
                        .map(|(i, l)| {
                            let n = i + 1;
                            let text = if powershell {
                                colour(l)
                            } else {
                                l.to_string().into_any()
                            };
                            view! {
                                <div class="l" id=format!("L{n}")><i>{n}</i><span>{text}</span></div>
                            }
                        })
                        .collect_view()
                        .into_any()
                }
            },
        })
    };
    // One tab per file, by role; the names follow the package (Detect-<name>.ps1).
    let tabs = Memo::new(move |_| {
        let mut out = vec![(files::SCRIPT.to_string(), SCRIPT_NAME.to_string())];
        c.preview.with(|p| {
            if let Some(p) = p {
                out.extend(p.files.iter().map(|f| (f.role.clone(), f.name.clone())));
            }
        });
        out
    });
    let tab = move |(role, name): (String, String)| {
        let (selected, click) = (role.clone(), role);
        view! {
            <button type="button" role="tab" class="file"
                aria-selected=move || (c.shown() == selected).to_string()
                on:click=move |_| {
                    if c.shown_untracked() != click {
                        // A file of its own starts at the top.
                        if let Some(Some(el)) = pre.try_get_untracked() {
                            el.set_scroll_top(0);
                        }
                        c.shown_file.set(click.clone());
                    }
                }>{name}</button>
        }
    };
    // Instead of marking every line when the template changed.
    let template_note = move || {
        c.flash_tick.track();
        c.flash
            .with_value(|f| f.template_changed)
            .then(|| view! { <span class="tpl-note">"Template changed"</span> })
    };
    view! {
        <aside class="script" aria-label="Live preview">
            <header>
                <div class="files" role="tablist" aria-label="Files a build writes">
                    <For each=move || tabs.get() key=|t| t.clone() children=tab />
                </div>
                <span>"live preview"</span>
                // The build writes the message into the strings file of every language.
                <span class="lang-note" title="The build writes the same line into Strings\\<language>\\strings.psd1 for every language."
                    hidden=move || c.shown() != files::STRINGS>"same in every language"</span>
                <span role="status">{template_note}</span>
                <span class="spacer"></span>
                <span>{move || c.preview.with(|p| p.as_ref().map(|p| format!("PSADT {}", p.psadt_version)))}</span>
            </header>
            <pre node_ref=pre>{body}</pre>
        </aside>
    }
}
