//! 9 Build: check the package, then build `Release`; the Test step runs it.

use adtwrap_types::{Diagnostic, Severity};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::{diag_list, head};
use crate::api;
use crate::dto::BuiltFiles;
use crate::linediff::{self, Op};
use crate::state::{BuildPane, Ctx, ctx};
use crate::widgets::log_view;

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
                                title="Run test (Ctrl+T)" on:click=move |_| c.test(false)>"Run test"</button>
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
                <button class="btn primary" type="button" title=move || crate::shell::build_title(c) prop:disabled=move || c.building.get() || c.read_only()
                    on:click=move |_| c.build()>{move || if c.building.get() { "Building…" } else { "Build" }}</button>
                <button class="btn" type="button" prop:disabled=move || c.building.get() || c.test_running.get() || c.read_only()
                    title=move || crate::shell::build_test_title(c)
                    on:click=move |_| c.build_and_test()>"Build and test"</button>
                {move || c.running_for(c.build_timer).map(|t| view! { <span class="hint elapsed">{format!("Building for {t}")}</span> })}
            </div>
            {move || (c.build_pane.get() != BuildPane::Log && (c.building.get() || c.build_log.with(|l| !l.is_empty()))).then(|| view! {
                <p class="note"><button type="button" class="linkbtn" on:click=move |_| c.build_pane.set(BuildPane::Log)>
                    {move || if c.building.get() { "Follow the build under Log" } else { "See the log of the build" }}</button></p>
            })}
        </section>
        {result}
        {super::publish::next_line(super::Step::Build)}
    }
}

/// The pane beside the Build step: what the next build changes, the build's log, and
/// the files as on the other steps.
pub fn side_pane() -> impl IntoView {
    let c = ctx();
    let busy = Signal::derive(move || c.building.get());
    crate::script::pane_frame(
        "Build",
        c.build_pane,
        vec![
            (BuildPane::Changes, "Changes", None),
            (BuildPane::Log, "Log", Some(busy)),
            (BuildPane::Script, "Script", None),
        ],
        move |p| match p {
            BuildPane::Changes => changes(c).into_any(),
            BuildPane::Log => build_log_view(c).into_any(),
            BuildPane::Script => view! { <crate::script::ScriptPane /> }.into_any(),
        },
    )
}

/// The build going on, or the last one of this window, and how it ended. The log is
/// made once: only the heading follows the clock, so a log scrolled up stays put.
fn build_log_view(c: Ctx) -> impl IntoView {
    let any = Memo::new(move |_| c.building.get() || c.build_log.with(|l| !l.is_empty()));
    let ended = move || {
        if c.building.get() {
            return None;
        }
        c.build_result.with(|r| {
            r.as_ref().map(|r| match r {
                Ok(b) => view! {
                    <p class="build-end ok">{format!("Built {}", b.package_name)}
                        {(!b.warnings.is_empty()).then(|| format!(" with {} warning(s)", b.warnings.len()))}</p>
                }
                .into_any(),
                Err(_) => view! {
                    <p class="build-end err-text">"The build failed: why is under Build, on the left."</p>
                }
                .into_any(),
            })
        })
    };
    move || {
        if !any.get() {
            return view! {
                <div class="side-body"><p class="note">"No build yet in this window. Build: its steps follow here as it runs, then how it ended."</p></div>
            }
            .into_any();
        }
        view! {
            <div class="side-body live">
                <p class="live-head">
                    <strong>{move || if c.building.get() { "Building" } else { "The last build in this window" }}</strong>
                    {move || c.running_for(c.build_timer).map(|t| view! { " "<span class="hint elapsed">{t}</span> })}
                </p>
                {log_view(c.build_log, build_line)}
                {ended}
            </div>
        }
        .into_any()
    }
}

/// One file as the next build writes it, against the release on disk.
struct Change {
    role: String,
    name: String,
    /// The release's text; `None` when it has no such file.
    old: Option<String>,
    new: String,
}

/// The files of the preview, the toolkit script first, as (role, name, text).
fn preview_files(c: Ctx) -> Vec<(String, String, String)> {
    c.preview.with(|p| {
        let Some(p) = p else {
            return Vec::new();
        };
        let script = p.script.as_ref().map(|s| {
            (
                crate::files::SCRIPT.to_string(),
                "Invoke-AppDeployToolkit.ps1".to_string(),
                // The byte order mark is no line of its own; the release is read without it.
                s.text.trim_start_matches('\u{feff}').to_string(),
            )
        });
        script
            .into_iter()
            .chain(
                p.files
                    .iter()
                    .map(|f| (f.role.clone(), f.name.clone(), f.text.clone())),
            )
            .collect()
    })
}

/// Each file of the preview with the text the release has for it.
fn pair(files: Vec<(String, String, String)>, built: &BuiltFiles) -> Vec<Change> {
    files
        .into_iter()
        .map(|(role, name, new)| Change {
            old: built
                .files
                .iter()
                .find(|b| b.role == role)
                .and_then(|b| b.text.clone()),
            role,
            name,
            new,
        })
        .collect()
}

/// Lines added and removed.
fn counts(ops: &[Op]) -> (usize, usize) {
    ops.iter().fold((0, 0), |(a, d), op| match op {
        Op::Add(_) => (a + 1, d),
        Op::Del(_) => (a, d + 1),
        Op::Same(..) => (a, d),
    })
}

/// What the next build changes in the release: each file the preview shows, compared
/// line by line with the one the last build wrote.
fn changes(c: Ctx) -> impl IntoView {
    // The files to ask the release for; asked again when the preview has others.
    let wanted = Memo::new(move |_| {
        preview_files(c)
            .into_iter()
            .map(|(role, name, _)| (role, name))
            .collect::<Vec<_>>()
    });
    Effect::new(move |_| {
        let w = wanted.get();
        if w.is_empty() || c.building.get() {
            return;
        }
        let stale = c
            .built_files
            .with_untracked(|b| b.as_ref().is_none_or(|(asked, _)| *asked != w));
        // Tracked, so a build that sets it back to None asks again.
        let none = c.built_files.with(Option::is_none);
        if stale || none {
            c.load_built_files(w);
        }
    });
    move || {
        if c.building.get() {
            return view! { <div class="side-body"><p class="note">"Building; the changes are compared again when it ends."</p></div> }.into_any();
        }
        let loaded = c.built_files.with(|b| b.as_ref().map(|(_, r)| r.clone()));
        let built = match loaded {
            None => return view! { <div class="side-body"><p class="note">"Reading the release…"</p></div> }.into_any(),
            Some(Err(e)) => return view! { <div class="side-body"><p class="err-text">{format!("The release could not be read: {e}")}</p></div> }.into_any(),
            Some(Ok(b)) => b,
        };
        let files = preview_files(c);
        if files.is_empty() {
            return view! { <div class="side-body"><p class="note">"The preview is not ready yet."</p></div> }.into_any();
        }
        let Some(at) = built.built_at.clone() else {
            return view! {
                <div class="side-body"><p class="note">"No release yet: the first build writes every file the Script tab shows."</p></div>
            }
            .into_any();
        };
        let list = pair(files, &built);
        let mut same = Vec::new();
        let mut changed = Vec::new();
        for ch in list {
            if ch.old.as_deref() == Some(ch.new.as_str()) {
                same.push(ch.name);
            } else {
                changed.push(ch);
            }
        }
        let head = if changed.is_empty() {
            view! { <p class="chg-head"><span class="badge ok">"no changes"</span>" The release built "{at.clone()}" is what the package builds now."</p> }.into_any()
        } else {
            let n = changed.len();
            view! { <p class="chg-head">{format!("The next build changes {n} file{} of the release built {at}.", if n == 1 { "" } else { "s" })}</p> }.into_any()
        };
        let same_line = (!same.is_empty() && !changed.is_empty()).then(|| {
            view! { <p class="note">"Unchanged: "{same.join(", ")}</p> }
        });
        view! {
            <div class="side-body chg">
                {head}
                {changed.into_iter().map(|ch| file_change(c, ch)).collect_view()}
                {same_line}
            </div>
        }
        .into_any()
    }
}

/// How many unchanged lines show around a change.
const CONTEXT: usize = 3;

/// One changed file: its counts and the changed lines with some around them.
fn file_change(c: Ctx, ch: Change) -> impl IntoView {
    let role = ch.role.clone();
    let show = move |_| {
        c.shown_file.set(role.clone());
        c.build_pane.set(BuildPane::Script);
    };
    let Some(old) = ch.old else {
        let n = ch.new.lines().count();
        return view! {
            <div class="chg-file">
                <h4><span class="mono">{ch.name}</span><span class="badge">"new"</span>
                    <button type="button" class="linkbtn" on:click=show>"Show"</button></h4>
                <p class="note">{format!("Not in the release yet; the next build writes it ({n} lines).")}</p>
            </div>
        }
        .into_any();
    };
    let Some(ops) = linediff::ops(&old, &ch.new) else {
        return view! {
            <div class="chg-file">
                <h4><span class="mono">{ch.name}</span><span class="badge warn">"changed"</span>
                    <button type="button" class="linkbtn" on:click=show>"Show"</button></h4>
                <p class="note">"Too much changed to compare line by line."</p>
            </div>
        }
        .into_any();
    };
    let (added, removed) = counts(&ops);
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = ch.new.lines().collect();
    let runs = linediff::unified(&ops, CONTEXT);
    let body = if runs.is_empty() {
        // Only line endings or the final line break differ.
        view! { <p class="note">"Only line endings differ."</p> }.into_any()
    } else {
        let blocks = runs
            .iter()
            .enumerate()
            .map(|(k, run)| {
                let line = |op: Op| match op {
                    Op::Same(_, j) | Op::Add(j) => b[j],
                    Op::Del(i) => a[i],
                };
                let pairs = partners(run);
                let rows = run
                    .iter()
                    .zip(pairs)
                    .map(|(&op, partner)| {
                        let (class, sign, o, n) = match op {
                            Op::Same(i, j) => ("same", " ", Some(i), Some(j)),
                            Op::Del(i) => ("del", "−", Some(i), None),
                            Op::Add(j) => ("add", "+", None, Some(j)),
                        };
                        let text = line(op);
                        let num =
                            |x: Option<usize>| x.map(|x| (x + 1).to_string()).unwrap_or_default();
                        // A replaced line marks what changed in it.
                        let shown = match partner {
                            Some(k) => {
                                let mut at = 0;
                                let mut parts = Vec::new();
                                for (f, t) in changed_parts(text, line(run[k])) {
                                    parts.push(text[at..f].to_string().into_any());
                                    parts.push(
                                        view! { <mark>{text[f..t].to_string()}</mark> }.into_any(),
                                    );
                                    at = t;
                                }
                                parts.push(text[at..].to_string().into_any());
                                parts.collect_view().into_any()
                            }
                            None => text.to_string().into_any(),
                        };
                        view! {
                            <div class=format!("chg-line {class}")>
                                <span class="ln">{num(o)}</span>
                                <span class="ln">{num(n)}</span>
                                <span class="sg" aria-hidden="true">{sign}</span>
                                <span class="tx">{shown}</span>
                            </div>
                        }
                    })
                    .collect_view();
                view! {
                    {(k > 0).then(|| view! { <div class="chg-gap" aria-hidden="true">"⋯"</div> })}
                    {rows}
                }
            })
            .collect_view();
        view! { <div class="chg-diff mono">{blocks}</div> }.into_any()
    };
    view! {
        <div class="chg-file">
            <h4>
                <span class="mono">{ch.name}</span>
                <span class="chg-count">
                    <span class="add">{format!("+{added}")}</span>" "
                    <span class="del">{format!("−{removed}")}</span>
                </span>
                <button type="button" class="linkbtn" on:click=show>"Show"</button>
            </h4>
            {body}
        </div>
    }
    .into_any()
}

/// For each line of `run`, the line it replaces or is replaced by: in a block of removed
/// lines followed by as many added ones, the first removed goes with the first added and
/// so on. Other lines have none.
fn partners(run: &[Op]) -> Vec<Option<usize>> {
    let mut out = vec![None; run.len()];
    let mut k = 0;
    while k < run.len() {
        let dels = run[k..]
            .iter()
            .take_while(|o| matches!(o, Op::Del(_)))
            .count();
        let adds = run[k + dels..]
            .iter()
            .take_while(|o| matches!(o, Op::Add(_)))
            .count();
        if dels > 0 && dels == adds {
            for d in 0..dels {
                out[k + d] = Some(k + dels + d);
                out[k + dels + d] = Some(k + d);
            }
        }
        k += (dels + adds).max(1);
    }
    out
}

/// The words of `line`, as byte ranges: runs of letters and digits, runs of white
/// space, and each other character alone.
fn words(line: &str) -> Vec<(usize, usize)> {
    let kind = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            1
        } else if c.is_whitespace() {
            2
        } else {
            0
        }
    };
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut last = None;
    for (i, c) in line.char_indices() {
        let k = kind(c);
        match out.last_mut() {
            Some(w) if k != 0 && last == Some(k) => w.1 = i + c.len_utf8(),
            _ => out.push((i, i + c.len_utf8())),
        }
        last = Some(k);
    }
    out
}

/// The parts of `line` that are not in `other`, word by word, as byte ranges in order;
/// neighbouring words are joined. All of it when the lines are too long to compare.
fn changed_parts(line: &str, other: &str) -> Vec<(usize, usize)> {
    let mine = words(line);
    let theirs = words(other);
    // One word a line, so the line comparison compares words.
    let join = |text: &str, ws: &[(usize, usize)]| {
        ws.iter()
            .map(|&(f, t)| &text[f..t])
            .collect::<Vec<_>>()
            .join("\n")
    };
    let Some(ops) = linediff::ops(&join(other, &theirs), &join(line, &mine)) else {
        return vec![(0, line.len())];
    };
    let mut out: Vec<(usize, usize)> = Vec::new();
    for op in ops {
        if let Op::Add(j) = op {
            let (f, t) = mine[j];
            match out.last_mut() {
                Some(last) if last.1 == f => last.1 = t,
                _ => out.push((f, t)),
            }
        }
    }
    out
}

/// What the build wrote or copied stands out in its log.
pub fn build_line(line: &str) -> &'static str {
    if line.starts_with("wrote") || line.starts_with("copied") {
        "ok"
    } else {
        ""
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
    fn a_replaced_line_marks_what_changed() {
        let old = "    -CloseProcessesCountdown 60 -PersistPrompt";
        let new = "    -CloseProcessesCountdown 90 -PersistPrompt -CustomText";
        let marked = |line: &str, other: &str| -> Vec<String> {
            changed_parts(line, other)
                .into_iter()
                .map(|(f, t)| line[f..t].to_string())
                .collect()
        };
        assert_eq!(marked(old, new), ["60"]);
        assert_eq!(marked(new, old), ["90", " -CustomText"]);
        assert_eq!(
            marked("CustomMessage = ''", "CustomMessage = 'Hej då'"),
            Vec::<String>::new()
        );
        assert_eq!(
            marked("CustomMessage = 'Hej då'", "CustomMessage = ''"),
            ["Hej då"]
        );
        assert!(marked("same", "same").is_empty());
    }

    #[test]
    fn removed_and_added_lines_pair_up() {
        let run = [
            Op::Same(0, 0),
            Op::Del(1),
            Op::Add(1),
            Op::Same(2, 2),
            Op::Del(3),
            Op::Del(4),
            Op::Add(3),
        ];
        assert_eq!(
            partners(&run),
            [None, Some(2), Some(1), None, None, None, None]
        );
    }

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
