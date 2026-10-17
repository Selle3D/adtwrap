//! The live script: what a build would write, with the lines of the selected part marked.

use leptos::prelude::*;

use crate::state::ctx;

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

#[component]
pub fn ScriptPane() -> impl IntoView {
    let c = ctx();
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

    // Bring the marked lines into view.
    Effect::new(move |_| {
        if let Some((start, _)) = marked() {
            request_animation_frame(move || {
                if let Some(el) = web_sys::window()
                    .and_then(|w| w.document())
                    .and_then(|d| d.get_element_by_id(&format!("L{start}")))
                {
                    let opts = web_sys::ScrollIntoViewOptions::new();
                    opts.set_block(web_sys::ScrollLogicalPosition::Center);
                    el.scroll_into_view_with_scroll_into_view_options(&opts);
                }
            });
        }
    });

    let fetching = RwSignal::new(false);
    let fetch = move |_| {
        fetching.set(true);
        leptos::task::spawn_local(async move {
            match crate::api::call::<String>("acquire_toolkit", crate::api::None {}).await {
                Ok(m) => {
                    c.say(m);
                    c.refresh_preview().await;
                }
                Err(e) => c.say(e),
            }
            fetching.set(false);
        });
    };
    let body = move || {
        c.preview.with(|p| match p {
            None => view! { <div class="placeholder">"Rendering…"</div> }.into_any(),
            Some(p) => match &p.script {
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
            },
        })
    };
    view! {
        <aside class="script" aria-label="Generated script">
            <header>
                <b>"Invoke-AppDeployToolkit.ps1"</b>
                <span>"live preview"</span>
                <span class="spacer"></span>
                <span>{move || c.preview.with(|p| p.as_ref().map(|p| format!("PSADT {}", p.psadt_version)))}</span>
            </header>
            <pre>{body}</pre>
        </aside>
    }
}
