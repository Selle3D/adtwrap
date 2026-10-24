//! 9 Build: check the package, then build `Release`; the Test step runs it.

use adtwrap_types::{Diagnostic, Severity};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::{diag_list, head};
use crate::api;
use crate::state::ctx;

pub fn view() -> impl IntoView {
    let c = ctx();
    c.span.set(None);
    let problems = move || {
        c.preview.with(|p| {
            p.iter()
                .flat_map(|p| p.diagnostics.iter().cloned())
                .collect::<Vec<_>>()
        })
    };
    let log = move || {
        c.build_log.with(|l| {
            l.iter()
                .map(|line| {
                    let class = if line.starts_with("wrote") || line.starts_with("copied") {
                        "ok"
                    } else {
                        ""
                    };
                    view! { <div class=class>{line.clone()}</div> }
                })
                .collect_view()
        })
    };
    // Whether the release on disk was built from the project as it is now; known for a
    // build made in this session.
    let state = move || {
        if c.building.get() {
            return None;
        }
        c.built.with(|b| {
            b.as_ref().map(|b| {
                if c.project.with(|p| p.as_ref() == Some(b)) {
                    view! { <span class="badge ok">"up to date"</span> }.into_any()
                } else {
                    view! { <span class="badge warn">"changed since the last build"</span> }
                        .into_any()
                }
            })
        })
    };
    let result = move || {
        c.build_result.get().map(|r| match r {
            Ok(b) => {
                let release = b.release.clone();
                view! {
                    <section class="group">
                        <h3>"Release"<span class="badge ok">"built"</span></h3>
                        <dl class="kv">
                            <dt>"Package"</dt><dd class="mono">{b.package_name.clone()}</dd>
                            <dt>"Folder"</dt><dd class="mono">{b.release.clone()}</dd>
                            <dt>"PSADT"</dt><dd>{format!("{} ({})", b.psadt_version, b.psadt_source)}</dd>
                            <dt>"Template"</dt><dd>{b.template.clone()}</dd>
                            <dt>"Warnings"</dt><dd>{b.warnings.len()}</dd>
                        </dl>
                        <div class="row-actions">
                            <button class="btn small" type="button" on:click=move |_| {
                                let p = release.clone();
                                spawn_local(async move { if let Err(e) = api::run("show_in_explorer", json!({ "path": p })).await { c.say(e) } });
                            }>"Show in Explorer"</button>
                            <button class="btn small" type="button" prop:disabled=move || c.test_running.get() || c.read_only()
                                title="Run the test (Ctrl+T)" on:click=move |_| c.test(false)>"Test it"</button>
                        </div>
                    </section>
                }
                .into_any()
            }
            Err(e) => {
                let (found, rest) = failed_on(&e);
                view! {
                    <section class="group">
                        <h3>"The build failed"</h3>
                        {(!found.is_empty()).then(|| diag_list(found))}
                        {(!rest.is_empty()).then(|| view! { <p class="err-text">{rest}</p> })}
                    </section>
                }
                .into_any()
            }
        })
    };
    view! {
        {head("Build", "Building writes Release\\PSADT, the detection script and manifest, and the documents. The toolkit is taken from the cache, the local module or a verified download.")}
        <section class="group">
            <h3>"Validation"</h3>
            {move || {
                let list = problems();
                if list.is_empty() {
                    view! { <p class="note">"No problems found."</p> }.into_any()
                } else {
                    view! {
                        <p class="note">"Errors stop the build. Pick a problem to go to its field."</p>
                        {diag_list(list)}
                    }.into_any()
                }
            }}
        </section>
        <section class="group">
            <h3>"Build"{state}</h3>
            <div class="grid">
                <div class="field wide">
                    <label>"Changelog line"</label>
                    <input type="text" aria-label="Changelog line" placeholder="What changed in this build"
                        prop:value=c.build_note on:input=move |ev| c.build_note.set(event_target_value(&ev)) />
                </div>
            </div>
            <div class="row-actions">
                <button class="btn primary" type="button" title="Build (Ctrl+B)" prop:disabled=move || c.building.get() || c.read_only()
                    on:click=move |_| c.build()>{move || if c.building.get() { "Building…" } else { "Build release" }}</button>
                <button class="btn" type="button" prop:disabled=move || c.building.get() || c.test_running.get() || c.read_only()
                    title="Builds, then runs the test in Windows Sandbox with the choices on the Test step (Ctrl+Shift+B)"
                    on:click=move |_| c.build_and_test()>"Build and test"</button>
                {move || c.running_for(c.build_timer).map(|t| view! { <span class="hint elapsed">{format!("Building for {t}")}</span> })}
            </div>
            <Show when=move || !c.build_log.with(Vec::is_empty)>
                <div class="log" style="margin-top:12px">{log}</div>
            </Show>
        </section>
        {result}
    }
}

/// A failed build's message as the diagnostics it lists (`error: install[2]: ...`) and
/// the rest of the text.
fn failed_on(message: &str) -> (Vec<Diagnostic>, String) {
    let mut found = Vec::new();
    let mut rest = Vec::new();
    for line in message.lines() {
        let parsed = [
            ("error: ", Severity::Error),
            ("warning: ", Severity::Warning),
        ]
        .into_iter()
        .find_map(|(prefix, severity)| {
            let (location, text) = line.strip_prefix(prefix)?.split_once(": ")?;
            (!location.contains(' ')).then(|| Diagnostic {
                severity,
                location: location.to_string(),
                message: text.to_string(),
            })
        });
        match parsed {
            Some(d) => found.push(d),
            None => rest.push(line),
        }
    }
    // "2 error(s):" only introduces the list.
    if !found.is_empty() {
        rest.retain(|l| !l.ends_with("error(s):"));
    }
    (found, rest.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_build_lists_its_problems() {
        let (found, rest) = failed_on(
            "2 error(s):\nerror: install[2].params.FilePath: `a.exe` is not in Files or SupportFiles\nerror: detection: there are no rules",
        );
        assert_eq!(
            found,
            [
                Diagnostic::error(
                    "install[2].params.FilePath",
                    "`a.exe` is not in Files or SupportFiles"
                ),
                Diagnostic::error("detection", "there are no rules"),
            ]
        );
        assert_eq!(rest, "");
        let (found, rest) = failed_on("the toolkit could not be downloaded: timed out");
        assert!(found.is_empty());
        assert_eq!(rest, "the toolkit could not be downloaded: timed out");
    }
}
