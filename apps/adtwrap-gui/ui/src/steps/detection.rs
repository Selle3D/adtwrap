//! 4 Detection: the rules a deployment tool uses to decide the app is installed. They go
//! into `Release\Detection`; the deployment script does not change.

use adtwrap_types::{DetectionRule, FileCheck, Project, RegistryCheck, VersionOp};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::{diagnostics, head};
use crate::api;
use crate::editor::CodeEditor;
use crate::state::{Ctx, Step, ctx};
use crate::widgets::{tag, untag};

const OPS: &[(&str, &str)] = &[
    ("equals", "equals"),
    ("not-equals", "not equal to"),
    ("greater-than", "greater than"),
    ("greater-than-or-equal", "greater than or equal to"),
    ("less-than", "less than"),
    ("less-than-or-equal", "less than or equal to"),
];

/// Which rules: the package's, those of one variant, or those that find a prerequisite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum List {
    Package,
    Variant(usize),
    Prerequisite(usize),
}

impl List {
    /// The key of the list, as `validate.rs` names it.
    fn key(self) -> String {
        match self {
            List::Package => "detection".into(),
            List::Variant(v) => format!("variants[{v}].detection"),
            List::Prerequisite(i) => format!("prerequisites[{i}].detection"),
        }
    }

    fn of(self, p: &Project) -> Option<&Vec<DetectionRule>> {
        match self {
            List::Package => Some(&p.detection),
            List::Variant(v) => p.variants.get(v).map(|x| &x.detection),
            List::Prerequisite(i) => p.prerequisites.get(i).map(|x| &x.detection),
        }
    }

    fn of_mut(self, p: &mut Project) -> Option<&mut Vec<DetectionRule>> {
        match self {
            List::Package => Some(&mut p.detection),
            List::Variant(v) => p.variants.get_mut(v).map(|x| &mut x.detection),
            List::Prerequisite(i) => p.prerequisites.get_mut(i).map(|x| &mut x.detection),
        }
    }
}

fn rule<T>(c: Ctx, l: List, i: usize, f: impl FnOnce(&DetectionRule) -> T) -> Option<T> {
    c.project
        .with(|p| p.as_ref().and_then(|p| l.of(p)?.get(i)).map(f))
}

/// Edits rule `i`; `field` names what changes, as in `detection[0].key`.
fn edit(c: Ctx, l: List, i: usize, field: &str, f: impl FnOnce(&mut DetectionRule)) {
    c.edit_at(format!("{}[{i}].{field}", l.key()), |p| {
        if let Some(r) = l.of_mut(p).and_then(|d| d.get_mut(i)) {
            f(r);
        }
    });
}

/// `at`: the context, the list and the rule's place in it.
fn field(
    at: (Ctx, List, usize),
    name: &'static str,
    label: &'static str,
    mono: bool,
    get: fn(&DetectionRule) -> Option<String>,
    set: fn(&mut DetectionRule, String),
) -> impl IntoView {
    let (c, l, i) = at;
    view! {
        // A product code (a GUID) gets a row of its own.
        <div class="field" class:wide=name == "product_code">
            <label>{label}</label>
            <input type="text" class:mono=mono aria-label=label
                prop:value=move || rule(c, l, i, get).flatten().unwrap_or_default()
                prop:readOnly=move || c.read_only()
                on:input=move |ev| { let v = event_target_value(&ev); edit(c, l, i, name, |r| set(r, v)) } />
        </div>
    }
}

/// `at`: the context, the list and the rule's place in it.
fn choose(
    at: (Ctx, List, usize),
    name: &'static str,
    label: &'static str,
    options: &'static [(&'static str, &'static str)],
    get: fn(&DetectionRule) -> Option<String>,
    set: fn(&mut DetectionRule, String),
) -> impl IntoView {
    let (c, l, i) = at;
    view! {
        <div class="field">
            <label>{label}</label>
            <select aria-label=label prop:disabled=move || c.read_only()
                on:change=move |ev| { let v = event_target_value(&ev); edit(c, l, i, name, |r| set(r, v)) }>
                {options.iter().map(|(v, text)| {
                    let v = *v;
                    view! { <option value=v selected=move || rule(c, l, i, get).flatten().as_deref() == Some(v)>{*text}</option> }
                }).collect_view()}
            </select>
        </div>
    }
}

fn opt(v: String) -> Option<String> {
    (!v.trim().is_empty()).then_some(v)
}

/// A registry or file check as (kind, operator).
fn split_reg(c: &RegistryCheck) -> (&'static str, Option<VersionOp>) {
    match c {
        RegistryCheck::Exists => ("exists", None),
        RegistryCheck::NotExists => ("not-exists", None),
        RegistryCheck::StringEquals => ("string-equals", None),
        RegistryCheck::StringNotEquals => ("string-not-equals", None),
        RegistryCheck::Version(o) => ("version", Some(*o)),
        RegistryCheck::Integer(o) => ("integer", Some(*o)),
    }
}

fn join_reg(kind: &str, op: VersionOp) -> RegistryCheck {
    match kind {
        "not-exists" => RegistryCheck::NotExists,
        "string-equals" => RegistryCheck::StringEquals,
        "string-not-equals" => RegistryCheck::StringNotEquals,
        "version" => RegistryCheck::Version(op),
        "integer" => RegistryCheck::Integer(op),
        _ => RegistryCheck::Exists,
    }
}

fn split_file(c: &FileCheck) -> (&'static str, Option<VersionOp>) {
    match c {
        FileCheck::Exists => ("exists", None),
        FileCheck::Version(o) => ("version", Some(*o)),
        FileCheck::SizeMb(o) => ("size-mb", Some(*o)),
        FileCheck::Modified(o) => ("modified", Some(*o)),
        FileCheck::Created(o) => ("created", Some(*o)),
    }
}

fn join_file(kind: &str, op: VersionOp) -> FileCheck {
    match kind {
        "version" => FileCheck::Version(op),
        "size-mb" => FileCheck::SizeMb(op),
        "modified" => FileCheck::Modified(op),
        "created" => FileCheck::Created(op),
        _ => FileCheck::Exists,
    }
}

fn op_of(r: &DetectionRule) -> Option<String> {
    match r {
        DetectionRule::Msi { op, .. } => Some(tag(op)),
        DetectionRule::Registry { check, .. } => split_reg(check).1.map(|o| tag(&o)),
        DetectionRule::File { check, .. } => split_file(check).1.map(|o| tag(&o)),
        DetectionRule::Script { .. } => None,
    }
}

fn set_op(r: &mut DetectionRule, v: String) {
    let Some(o) = untag::<VersionOp>(&v) else {
        return;
    };
    match r {
        DetectionRule::Msi { op, .. } => *op = o,
        DetectionRule::Registry { check, .. } => *check = join_reg(split_reg(check).0, o),
        DetectionRule::File { check, .. } => *check = join_file(split_file(check).0, o),
        DetectionRule::Script { .. } => {}
    }
}

fn rule_editor(c: Ctx, l: List, i: usize, kind: &'static str) -> impl IntoView {
    let has_op = Memo::new(move |_| rule(c, l, i, |r| op_of(r).is_some()).unwrap_or(false));
    let ops = move || {
        has_op
            .get()
            .then(|| choose((c, l, i), "op", "Operator", OPS, op_of, set_op))
    };
    let body = match kind {
        "msi" => view! {
            <div class="grid">
                {field((c, l, i), "product_code", "Product code", true,
                    |r| match r { DetectionRule::Msi { product_code, .. } => Some(product_code.clone()), _ => None },
                    |r, v| if let DetectionRule::Msi { product_code, .. } = r { *product_code = v })}
                {field((c, l, i), "version", "Version (optional)", true,
                    |r| match r { DetectionRule::Msi { version, .. } => version.clone(), _ => None },
                    |r, v| if let DetectionRule::Msi { version, .. } = r { *version = opt(v) })}
                {ops}
            </div>
        }.into_any(),
        "registry" => view! {
            <div class="grid">
                {choose((c, l, i), "hive", "Hive", &[("HKLM", "HKLM"), ("HKCU", "HKCU"), ("HKCR", "HKCR"), ("HKU", "HKU")],
                    |r| match r { DetectionRule::Registry { hive, .. } => Some(hive.clone()), _ => None },
                    |r, v| if let DetectionRule::Registry { hive, .. } = r { *hive = v })}
                <div class="field wide">{field((c, l, i), "key", "Key", true,
                    |r| match r { DetectionRule::Registry { key, .. } => Some(key.clone()), _ => None },
                    |r, v| if let DetectionRule::Registry { key, .. } = r { *key = v })}</div>
                {field((c, l, i), "value", "Value name (empty: the key)", true,
                    |r| match r { DetectionRule::Registry { value, .. } => value.clone(), _ => None },
                    |r, v| if let DetectionRule::Registry { value, .. } = r { *value = opt(v) })}
                {choose((c, l, i), "check", "Check", &[("exists", "exists"), ("not-exists", "does not exist"), ("string-equals", "text equals"),
                        ("string-not-equals", "text not equal to"), ("version", "version"), ("integer", "number")],
                    |r| match r { DetectionRule::Registry { check, .. } => Some(split_reg(check).0.to_string()), _ => None },
                    |r, v| if let DetectionRule::Registry { check, .. } = r {
                        let op = split_reg(check).1.unwrap_or_default();
                        *check = join_reg(&v, op);
                    })}
                {ops}
                {field((c, l, i), "data", "Data", true,
                    |r| match r { DetectionRule::Registry { data, .. } => data.clone(), _ => None },
                    |r, v| if let DetectionRule::Registry { data, .. } = r { *data = opt(v) })}
                {wow(c, l, i)}
            </div>
        }.into_any(),
        "file" => view! {
            <div class="grid">
                <div class="field wide">{field((c, l, i), "path", "Folder", true,
                    |r| match r { DetectionRule::File { path, .. } => Some(path.clone()), _ => None },
                    |r, v| if let DetectionRule::File { path, .. } = r { *path = v })}</div>
                {field((c, l, i), "file", "File", true,
                    |r| match r { DetectionRule::File { file, .. } => Some(file.clone()), _ => None },
                    |r, v| if let DetectionRule::File { file, .. } = r { *file = v })}
                {choose((c, l, i), "check", "Check", &[("exists", "exists"), ("version", "file version"), ("size-mb", "size in MB"),
                        ("modified", "modified date"), ("created", "created date")],
                    |r| match r { DetectionRule::File { check, .. } => Some(split_file(check).0.to_string()), _ => None },
                    |r, v| if let DetectionRule::File { check, .. } = r {
                        let op = split_file(check).1.unwrap_or_default();
                        *check = join_file(&v, op);
                    })}
                {ops}
                {field((c, l, i), "value", "Value", true,
                    |r| match r { DetectionRule::File { value, .. } => value.clone(), _ => None },
                    |r, v| if let DetectionRule::File { value, .. } = r { *value = opt(v) })}
                {wow(c, l, i)}
            </div>
        }.into_any(),
        _ => view! {
            <div class="field wide">
                <label>"PowerShell: write output and exit 0 when installed"</label>
                <CodeEditor
                    value=Signal::derive(move || rule(c, l, i, |r| match r { DetectionRule::Script { script } => script.clone(), _ => String::new() }).unwrap_or_default())
                    read_only=Signal::derive(move || c.read_only())
                    on_change=move |v| edit(c, l, i, "script", |r| if let DetectionRule::Script { script } = r { *script = v }) />
            </div>
        }.into_any(),
    };
    let title = match kind {
        "msi" => "MSI product",
        "registry" => "Registry",
        "file" => "File",
        _ => "Script",
    };
    view! {
        <section class="group" data-key=format!("{}[{i}]", l.key())>
            <h3><span class="badge kind">{title}</span>{format!("Rule {}", i + 1)}<span class="spacer"></span>
                <button aria-label=format!("Remove rule {}", i + 1) class="btn small" type="button" prop:disabled=move || c.read_only()
                    on:click=move |_| c.remove(format!("Rule {} removed", i + 1), |p| { if let Some(d) = l.of_mut(p) && i < d.len() { d.remove(i); } })>"Remove"</button>
            </h3>
            {body}
        </section>
    }
}

fn wow(c: Ctx, l: List, i: usize) -> impl IntoView {
    view! {
        <label class="toggle"><input type="checkbox"
            prop:checked=move || rule(c, l, i, |r| matches!(r, DetectionRule::Registry { wow6432: true, .. } | DetectionRule::File { wow6432: true, .. })).unwrap_or(false)
            prop:disabled=move || c.read_only()
            on:change=move |ev| {
                let v = event_target_checked(&ev);
                edit(c, l, i, "wow6432", |r| match r {
                    DetectionRule::Registry { wow6432, .. } | DetectionRule::File { wow6432, .. } => *wow6432 = v,
                    _ => {}
                });
            } />
            <span>"32-bit location"<small>"Look in the WOW6432Node / Program Files (x86) view."</small></span></label>
    }
}

/// The rules of `l` with their editors, and a note when there are none.
pub(super) fn rule_list(c: Ctx, l: List, empty: &'static str) -> impl IntoView {
    let rows = Memo::new(move |_| {
        c.project.with(|p| {
            p.as_ref()
                .and_then(|p| l.of(p))
                .map(|d| {
                    d.iter()
                        .enumerate()
                        .map(|(i, r)| (i, r.kind()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    });
    view! {
        <For each=move || rows.get() key=|r| *r children=move |(i, kind)| rule_editor(c, l, i, kind) />
        <Show when=move || rows.with(Vec::is_empty)>
            <p class="note">{empty}</p>
        </Show>
    }
}

/// The buttons that add a rule to `l`; an MSI rule of the package starts from the
/// imported installer's product code.
pub(super) fn add_buttons(c: Ctx, l: List) -> impl IntoView {
    let add = move |r: DetectionRule| {
        move |_| {
            let r = r.clone();
            c.edit(|p| {
                if let Some(d) = l.of_mut(p) {
                    d.push(r);
                }
            })
        }
    };
    let msi = move || {
        if l != List::Package {
            return String::new();
        }
        c.project.with(|p| {
            p.as_ref()
                .and_then(|p| p.source.as_ref())
                .and_then(|s| s.product_code.clone())
                .unwrap_or_default()
        })
    };
    // The application's uninstall entry and its DisplayVersion: the product code when the
    // package has one, else `{GUID}` to replace; the 32-bit view for a 32-bit app.
    let uninstall_entry = move || {
        let (code, version, x86) = c.project.with(|p| {
            p.as_ref().map_or((None, String::new(), false), |p| {
                (
                    p.source.as_ref().and_then(|s| s.product_code.clone()),
                    p.app.version.clone(),
                    p.app.arch == adtwrap_types::Arch::X86,
                )
            })
        });
        DetectionRule::Registry {
            hive: "HKLM".into(),
            key: format!(
                "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{}",
                code.unwrap_or_else(|| "{GUID}".into())
            ),
            value: Some("DisplayVersion".into()),
            check: RegistryCheck::Version(VersionOp::GreaterThanOrEqual),
            data: (!version.trim().is_empty()).then_some(version),
            wow6432: x86,
        }
    };
    view! {
        <button class="btn" type="button" prop:disabled=move || c.read_only() on:click=move |ev| {
            add(DetectionRule::Msi { product_code: msi(), version: None, op: VersionOp::default() })(ev)
        }>"+ MSI"</button>
        <button class="btn" type="button" prop:disabled=move || c.read_only()
            title="The app's entry under ...\\CurrentVersion\\Uninstall and its DisplayVersion; replace {GUID} with the entry's key"
            on:click=move |ev| add(uninstall_entry())(ev)>"+ Uninstall entry"</button>
        <button class="btn" type="button" prop:disabled=move || c.read_only() on:click=add(DetectionRule::Registry {
            hive: "HKLM".into(), key: String::new(), value: None, check: RegistryCheck::Exists, data: None, wow6432: false })>"+ Registry"</button>
        <button class="btn" type="button" prop:disabled=move || c.read_only() on:click=add(DetectionRule::File {
            path: String::new(), file: String::new(), check: FileCheck::Exists, value: None, wow6432: false })>"+ File"</button>
        <button class="btn" type="button" prop:disabled=move || c.read_only() on:click=add(DetectionRule::Script { script: String::new() })>"+ Script"</button>
    }
}

/// A variant's own rules, under where it applies.
fn variant_group(c: Ctx, v: usize) -> impl IntoView {
    let title = move || {
        c.project.with(|p| {
            p.as_ref()
                .and_then(|p| p.variants.get(v))
                .map(|x| format!("Only on {} (variant {})", x.describe(), x.name))
                .unwrap_or_default()
        })
    };
    view! {
        <div class="variant-rules" data-key=format!("variants[{v}].detection")>
            <h3 style="margin:18px 0 6px">{title}</h3>
            {rule_list(c, List::Variant(v), "No rules of its own: the package's rules decide here too.")}
            <div class="row-actions">{add_buttons(c, List::Variant(v))}</div>
        </div>
    }
}

pub fn view() -> impl IntoView {
    let c = ctx();
    c.span.set(None);
    let variants = Memo::new(move |_| {
        c.project
            .with(|p| p.as_ref().map_or(0, |p| p.variants.len()))
    });
    // An application that only installs per user leaves nothing on the machine to find but
    // its Active Setup entry; the rules come from the generator, as the build writes them.
    let per_user_installer = move || {
        c.project
            .with(|p| p.as_ref().is_some_and(|p| p.per_user.installer.is_some()))
    };
    let use_active_setup = move || {
        let Some(project) = c.project.get_untracked() else {
            return;
        };
        spawn_local(async move {
            match api::call::<Vec<DetectionRule>>("per_user_detection", json!({ "project": project }))
                .await
            {
                Ok(rules) if rules.is_empty() => c.say(
                    "The Active Setup version needs a version of up to four numbers and a numeric revision",
                ),
                Ok(rules) => {
                    c.edit(|p| p.detection = rules);
                    c.say_undo("Detection now looks for this version's Active Setup entry");
                }
                Err(e) => c.say(e),
            }
        });
    };
    // The rules there are go: asked first when there are any.
    let active_setup = move |_| {
        let n = c
            .project
            .with_untracked(|p| p.as_ref().map_or(0, |p| p.detection.len()));
        if n == 0 {
            use_active_setup();
        } else {
            c.confirm(
                "Detect by the Active Setup key",
                format!("The {n} rule(s) there now are replaced by one for this version's entry under HKLM\\SOFTWARE\\Microsoft\\Active Setup\\Installed Components."),
                "Replace the rules",
                use_active_setup,
            );
        }
    };
    view! {
        {head("Detection", "All rules must match for the app to count as installed. They are written to Release\\Detection as a script and in the manifest.")}
        {diagnostics(Step::Detection)}
        <Show when=move || { variants.get() > 0 }>
            <p class="note">"The package's rules must always match. A variant's rules are checked only on the computers it applies to. With rules of a variant, Intune always gets the detection script."</p>
            <h3 style="margin:12px 0 6px">"Package rules"</h3>
        </Show>
        {rule_list(c, List::Package, "No rules yet. An MSI gets one from its product code when it is imported.")}
        <div class="row-actions">
            {add_buttons(c, List::Package)}
            <Show when=per_user_installer>
                <button class="btn" type="button" title="Replace the rules with this version's entry under HKLM\\SOFTWARE\\Microsoft\\Active Setup\\Installed Components"
                    prop:disabled=move || c.read_only() on:click=active_setup>"Use Active Setup key"</button>
            </Show>
        </div>
        <For each=move || 0..variants.get() key=|v| *v children=move |v| variant_group(c, v) />
        {suggestions(c)}
    }
}

/// Rules the last sandbox test suggests from what the install added: its uninstall entry
/// and its main program. "Use what the test found" takes the uninstall entry for detection
/// and its name for the uninstall in one go.
fn suggestions(c: Ctx) -> impl IntoView {
    // Read from the runs in Ctx: a test that ends while this step is open lands there
    // too, and the list follows.
    if c.test_info.with_untracked(Option::is_none) {
        c.load_tests();
    }
    let found = move || {
        c.test_info.with(|i| {
            i.as_ref()?
                .runs
                .iter()
                .rev()
                .find(|r| !r.suggestions.is_empty())
                .map(|r| {
                    (
                        r.when.clone(),
                        r.suggestions.clone(),
                        r.uninstall_entries.clone(),
                    )
                })
        })
    };
    let busy = RwSignal::new(false);
    let apply_findings = move || {
        let Some(dir) = c.project_dir() else { return };
        busy.set(true);
        spawn_local(async move {
            // What is still waiting to be saved goes first; the backend edits the file.
            if !c.saved().await {
                busy.set(false);
                return;
            }
            match api::call::<Vec<String>>("apply_test_findings", json!({ "project_dir": dir }))
                .await
            {
                Ok(notes) => {
                    c.note(format!("{}: {}", c.package_name(), notes.join(". ")));
                    c.reload();
                }
                Err(e) => c.say(e),
            }
            busy.set(false);
        });
    };
    // Detection and the uninstall change together: asked first.
    let apply = move |_| {
        let names = found()
            .map(|(_, _, entries)| {
                entries
                    .iter()
                    .map(|u| u.display_name.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        c.confirm(
            "Use what the test found",
            format!("Detection gets a rule for the uninstall entry the test found ({names}), in place of the placeholder rule or as the first rule, and the Uninstall-ADTApplication steps of the uninstall look for its name. When Behaviour closes no processes yet, it closes the programs the install added. Rules you wrote yourself stay."),
            "Add the rule",
            apply_findings,
        );
    };
    let in_use = move |rule: &DetectionRule| {
        c.project.with(|p| {
            p.as_ref().is_some_and(|p| {
                p.detection.contains(rule) || p.variants.iter().any(|v| v.detection.contains(rule))
            })
        })
    };
    let variant_names = move || {
        c.project.with(|p| {
            p.as_ref()
                .map(|p| {
                    p.variants
                        .iter()
                        .map(|v| v.name.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    };
    move || {
        found().map(|(when, list, entries)| {
            let names = entries
                .iter()
                .map(|u| format!("{} {}", u.display_name, u.display_version))
                .collect::<Vec<_>>()
                .join(", ");
            view! {
                <section class="group">
                    <h3>"Suggested by the last test"</h3>
                    <p class="note">{format!("What the install added in Windows Sandbox ({when}) points to these rules. Version rules match this version and newer.")}</p>
                    {(!entries.is_empty()).then(|| view! {
                        <div style="display:flex;gap:10px;align-items:center;margin:8px 0 12px;flex-wrap:wrap">
                            <button type="button" class="btn primary small"
                                prop:disabled=move || c.read_only() || busy.get() on:click=apply>"Use what the test found"</button>
                            <span class="note" style="margin:0">{format!("Detection by the uninstall entry and the uninstall by its name ({names})")}</span>
                        </div>
                    })}
                    <ul class="fp-ignored">{list.into_iter().map(|s| {
                        let rule = s.rule.clone();
                        let check = s.rule.clone();
                        view! {
                            <li><span class="badge kind">{s.rule.kind().to_uppercase()}</span><code>{s.title}</code>
                                <button type="button" class="btn small"
                                    prop:disabled=move || c.read_only() || in_use(&check)
                                    on:click=move |_| { let r = rule.clone(); c.edit(|p| p.detection.push(r)); }>
                                    {let check = s.rule.clone(); move || if in_use(&check) { "In use" } else { "Use as detection rule" }}</button>
                                {move || variant_names().into_iter().enumerate().map(|(v, n)| {
                                    let rule = s.rule.clone();
                                    let check = s.rule.clone();
                                    view! {
                                        <button type="button" class="btn small"
                                            title={let check = s.rule.clone(); move || if in_use(&check) { "Already a detection rule" } else { "Add it to this variant's own rules" }}
                                            prop:disabled=move || c.read_only() || in_use(&check)
                                            on:click=move |_| { let r = rule.clone(); c.edit(|p| if let Some(x) = p.variants.get_mut(v) { x.detection.push(r) }); }>
                                            {format!("Only for {n}")}</button>
                                    }
                                }).collect_view()}</li>
                        }
                    }).collect_view()}</ul>
                </section>
            }
        })
    }
}
