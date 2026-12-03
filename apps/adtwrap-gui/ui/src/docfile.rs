//! The company's files edited as text in Settings: a template's script, and the extension
//! modules (the company's, and a template's own). One editor for all of them: saved a
//! moment after typing stops, each save naming the version it was read as, so a
//! colleague's save since is refused instead of written over. Every editor on screen is
//! known to the window ([`Ctx::docs`]), so Ctrl+S and closing save what waits in each.

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};

use crate::api;
use crate::editor::CodeEditor;
use crate::state::{Ctx, pause};

/// A file an editor writes.
#[derive(Debug, Clone, PartialEq)]
pub enum DocFile {
    /// A template's own `Invoke-AppDeployToolkit.ps1`.
    Script { company: String, template: String },
    /// `PSAppDeployToolkit.Extensions.psm1`: the company's (no template) or a template's.
    Extensions {
        company: String,
        template: Option<String>,
    },
}

impl DocFile {
    /// What it is, in a sentence: "the template script".
    pub fn what(&self) -> String {
        match self {
            DocFile::Script { .. } => "the template script".into(),
            DocFile::Extensions { template: None, .. } => "the company's extension module".into(),
            DocFile::Extensions {
                template: Some(t), ..
            } => format!("the extension module of template {t}"),
        }
    }

    fn get(&self, create: bool) -> (&'static str, Value) {
        match self {
            DocFile::Script { company, template } => (
                "template_script_get",
                json!({ "company": company, "name": template, "create": create }),
            ),
            DocFile::Extensions { company, template } => (
                "extensions_get",
                json!({ "company": company, "template": template, "create": create }),
            ),
        }
    }

    fn save(&self, text: &str, read_as: Option<String>) -> (&'static str, Value) {
        match self {
            DocFile::Script { company, template } => (
                "template_script_save",
                json!({ "company": company, "name": template, "text": text, "read_as": read_as }),
            ),
            DocFile::Extensions { company, template } => (
                "extensions_save",
                json!({ "company": company, "template": template, "text": text, "read_as": read_as }),
            ),
        }
    }
}

/// Whether a refused save was refused for a colleague's save since (the backend's words).
pub fn changed_elsewhere(e: &str) -> bool {
    e.contains("changed by someone else")
}

/// Why a file was not saved when a colleague saved it first.
pub const CHANGED_ELSEWHERE: &str =
    "someone else saved it since it was read here. Reload shows their version.";

/// One editor's state. Its signals belong to the editor and go with it; the window reaches
/// them only while it is on screen.
#[derive(Clone, Copy)]
pub struct Doc {
    file: StoredValue<DocFile>,
    /// The mark of the file as read or last saved here; a save names it.
    mark: StoredValue<Option<String>>,
    /// A save was refused for a colleague's save since; nothing more is saved until Reload.
    pub conflict: RwSignal<bool>,
    /// A save is on its way; the next one waits for it, so it names the mark that one gives.
    saving: StoredValue<bool>,
    /// Text typed and not saved yet.
    pending: StoredValue<Option<String>>,
}

impl Doc {
    /// The state of an editor of `file`, known to the window until the editor goes.
    pub fn new(c: Ctx, file: DocFile) -> Doc {
        let doc = Doc {
            file: StoredValue::new(file),
            mark: StoredValue::new(None),
            conflict: RwSignal::new(false),
            saving: StoredValue::new(false),
            pending: StoredValue::new(None),
        };
        c.docs.update_value(|d| d.push(doc));
        on_cleanup(move || {
            // Text still waiting is saved as the editor goes (leaving the tab, Settings).
            if let Some(Some(t)) = doc.pending.try_update_value(Option::take) {
                spawn_local(async move {
                    let _ = doc.write(t).await;
                });
            }
            c.docs.try_update_value(|d| {
                d.retain(|x| x.file != doc.file);
            });
        });
        doc
    }

    pub fn file(self) -> Option<DocFile> {
        self.file.try_get_value()
    }

    /// What it is, for messages: "the template script".
    pub fn what(self) -> String {
        self.file().map(|f| f.what()).unwrap_or_default()
    }

    /// The text typed and not saved yet, taken: it is saved by whoever takes it.
    pub fn take_pending(self) -> Option<String> {
        self.pending.try_update_value(Option::take).flatten()
    }

    /// Takes `mark` as the version the file was seen as, when it was not read here: a
    /// removal from the list then names the version the list showed.
    fn seen_as(self, mark: Option<String>) {
        if self.mark.try_with_value(Option::is_none) == Some(true) {
            self.mark.try_set_value(mark);
        }
    }

    fn set_pending(self, text: Option<String>) {
        self.pending.try_set_value(text);
    }

    /// Reads the file (`create`: a missing one is started); the mark is taken from it.
    async fn read(self, create: bool) -> Result<Option<Value>, String> {
        let file = self.file().ok_or_else(String::new)?;
        let (cmd, args) = file.get(create);
        let v = api::call::<Option<Value>>(cmd, args).await?;
        self.mark.try_set_value(mark_of(v.as_ref()));
        self.conflict.try_set(false);
        Ok(v)
    }

    /// Saves `text` as the file; the answer is the backend's (`None` when the file was
    /// removed). After a refused save nothing is written until the file is read again.
    pub async fn write(self, text: String) -> Result<Option<Value>, String> {
        while self.saving.try_get_value() == Some(true) {
            pause(25).await;
        }
        if self.conflict.try_get_untracked() != Some(false) {
            return Err(CHANGED_ELSEWHERE.into());
        }
        let file = self.file().ok_or_else(String::new)?;
        self.saving.try_set_value(true);
        let (cmd, args) = file.save(&text, self.mark.try_get_value().flatten());
        let r = api::call::<Option<Value>>(cmd, args).await;
        self.saving.try_set_value(false);
        match r {
            Ok(v) => {
                self.mark.try_set_value(mark_of(v.as_ref()));
                Ok(v)
            }
            Err(e) if changed_elsewhere(&e) => {
                self.conflict.try_set(true);
                Err(CHANGED_ELSEWHERE.into())
            }
            Err(e) => Err(e),
        }
    }
}

fn mark_of(v: Option<&Value>) -> Option<String> {
    v.and_then(|v| v.get("mark"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// The words of one editor.
pub struct Spec {
    pub title: &'static str,
    pub note: &'static str,
    /// Starts the file when there is none ("Customise the script…").
    pub create: &'static str,
    pub edit: &'static str,
    /// Removes the file, after asking ("Use the toolkit's…").
    pub remove: &'static str,
    pub remove_title: &'static str,
    pub remove_text: &'static str,
    pub remove_ok: &'static str,
}

/// The editor of `file`: a button to start it when there is none (`exists` false), else
/// one to open it; open, the text with its save state, and Reload after a refused save.
/// `writable`: the company's folder lets this packager change it. `seen`: the mark of the
/// file as the caller read it (for a removal before the editor was opened). `info` is
/// shown between the note and the buttons. `after` gets every answer that changed what the
/// file is (read, saved, created, removed: `None`).
#[allow(clippy::too_many_arguments)]
pub fn editor(
    c: Ctx,
    file: DocFile,
    spec: Spec,
    exists: Signal<bool>,
    writable: Signal<bool>,
    seen: Signal<Option<String>>,
    info: impl IntoView + 'static,
    after: impl Fn(Option<Value>) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let Spec {
        title,
        note,
        create,
        edit,
        remove: remove_label,
        remove_title,
        remove_text,
        remove_ok,
    } = spec;
    let doc = Doc::new(c, file);
    let conflict = doc.conflict;
    let text = RwSignal::new(None::<String>);
    let problems = RwSignal::new(Vec::<String>::new());
    // "saved", "saving…" or "not saved", as for NOTES.md.
    let state = RwSignal::new("saved");
    let get = move |create: bool| {
        spawn_local(async move {
            match doc.read(create).await {
                Ok(v) => {
                    state.try_set("saved");
                    problems.try_set(Vec::new());
                    let t = v
                        .as_ref()
                        .and_then(|v| v.get("text"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    text.try_set(t);
                    after(v);
                }
                Err(e) => c.fail(e),
            }
        });
    };
    let write = move |t: String| {
        spawn_local(async move {
            match doc.write(t).await {
                Ok(v) => {
                    let p = v
                        .as_ref()
                        .and_then(|v| v.get("problems"))
                        .and_then(|p| serde_json::from_value::<Vec<String>>(p.clone()).ok())
                        .unwrap_or_default();
                    problems.try_set(p);
                    state.try_set("saved");
                    after(v);
                }
                Err(_) if conflict.try_get_untracked() == Some(true) => {
                    state.try_set("not saved");
                }
                Err(e) => {
                    state.try_set("not saved");
                    c.fail(format!("{} was not saved: {e}", capital(&doc.what())));
                }
            }
        });
    };
    // Saved a moment after typing stops; the text waits in the window's state meanwhile,
    // so Ctrl+S, leaving the tab or closing the window saves it too.
    let typed = RwSignal::new(0u32);
    let on_change = move |t: String| {
        // After a refused save nothing more is saved: the text stays on screen until Reload.
        if conflict.get_untracked() {
            doc.set_pending(None);
            state.set("not saved");
            return;
        }
        doc.set_pending(Some(t));
        state.set("saving…");
        let n = typed.get_untracked() + 1;
        typed.set(n);
        set_timeout(
            move || {
                if typed.try_get_untracked() != Some(n) {
                    return;
                }
                match doc.take_pending() {
                    Some(t) => write(t),
                    // Saved meanwhile with the rest (Ctrl+S); a failure was said there.
                    None => {
                        if conflict.try_get_untracked() != Some(true) {
                            state.try_set("saved");
                        }
                    }
                }
            },
            std::time::Duration::from_millis(800),
        );
    };
    let remove = move |_| {
        c.confirm_danger(remove_title, remove_text, remove_ok, move || {
            // Text still waiting would bring the file back.
            doc.set_pending(None);
            doc.seen_as(seen.get_untracked());
            text.set(None);
            write(String::new());
        });
    };
    let read_only = Signal::derive(move || !writable.get());
    let big = RwSignal::new(false);
    view! {
        <h4 class="script-head">{title}
            <span class="save-state" hidden=move || text.with(Option::is_none)>
                // A refused save (here or on Ctrl+S) leaves the text unsaved whatever was said.
                {move || if conflict.get() { "not saved" } else { state.get() }}</span></h4>
        <p class="note gap-below">{note}</p>
        {info}
        {move || conflict.get().then(|| conflict_line(move || get(false)))}
        {move || match (exists.get(), text.get()) {
            (false, _) => view! {
                <button class="btn small" type="button" prop:disabled=read_only on:click=move |_| get(true)>{create}</button>
            }.into_any(),
            (true, None) => view! {
                <button class="btn small" type="button" on:click=move |_| get(false)>{edit}</button>
                " "
                <button class="btn small danger" type="button" prop:disabled=read_only on:click=remove>{remove_label}</button>
            }.into_any(),
            (true, Some(t)) => view! {
                // Expanded, it fills the window; Esc or the button brings it back.
                <div class="code-frame" class:expanded=move || big.get()
                    on:keydown=move |ev| if ev.key() == "Escape" && big.get_untracked() { big.set(false) }>
                    // On a row of its own, so it covers nothing above the editor.
                    <div class="code-tools">
                        <button class="btn small" type="button" title=move || if big.get() { "Back to its place (Esc)" } else { "Fill the window with the editor" }
                            on:click=move |_| big.update(|b| *b = !*b)>
                            {move || if big.get() { "Shrink (Esc)" } else { "Expand" }}</button>
                    </div>
                    <CodeEditor value=Signal::stored(t) read_only=read_only on_change=on_change height="calc(100vh - 260px)" />
                </div>
                {move || problems.get().into_iter().map(|p| view! { <p class="warn-text">{p}</p> }).collect_view()}
                <div class="row-actions">
                    <button class="btn small" type="button" on:click=move |_| text.set(None)>"Close the editor"</button>
                    <button class="btn small danger" type="button" prop:disabled=read_only on:click=remove>{remove_label}</button>
                </div>
            }.into_any(),
        }}
    }
}

/// The line in an editor whose save was refused, with Reload.
pub fn conflict_line(reload: impl Fn() + 'static) -> impl IntoView {
    view! {
        <p class="err-text conflict-line" role="alert">
            <span>"Changed by someone else. Reload to see their version; your unsaved change here is not saved."</span>
            <button class="btn small" type="button" on:click=move |_| reload()>"Reload"</button>
        </p>
    }
}

pub(crate) fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}
