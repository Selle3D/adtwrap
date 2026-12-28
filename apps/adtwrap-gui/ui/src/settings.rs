//! Settings, in tabs: the app, the active company, templates, testing, the toolkit and
//! publishing.
//!
//! Personal settings are kept in `%APPDATA%\adtwrap\settings.toml`, company ones in
//! `<root>\.adtwrap\company.toml`; both are saved as each field is left.

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};

use crate::api;
use crate::dto::{CompanyView, FoundCompany, Settings};
use crate::state::{Ctx, Modal, ctx};
use crate::steps::{TEST_CHECKS, TEST_SEQUENCES};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    App,
    Company,
    Templates,
    Test,
    Toolkit,
    Publishing,
}

impl Tab {
    const ALL: [Tab; 6] = [
        Tab::App,
        Tab::Company,
        Tab::Templates,
        Tab::Test,
        Tab::Toolkit,
        Tab::Publishing,
    ];

    /// For the tab's id.
    fn key(self) -> &'static str {
        match self {
            Tab::App => "app",
            Tab::Company => "company",
            Tab::Templates => "templates",
            Tab::Test => "test",
            Tab::Toolkit => "toolkit",
            Tab::Publishing => "publishing",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Tab::App => "App",
            Tab::Company => "Company",
            Tab::Templates => "Templates",
            Tab::Test => "Test and sandbox",
            Tab::Toolkit => "Toolkit",
            Tab::Publishing => "Publishing",
        }
    }
}

/// The active company's settings, for the tabs that show them. Async code reaches the
/// window through `c`: after an `.await` there is no context to look up.
#[derive(Clone, Copy)]
struct Co {
    c: Ctx,
    view: RwSignal<Option<CompanyView>>,
    error: RwSignal<Option<String>>,
    /// The patterns of `.adtwrap\footprint-ignore.txt`.
    ignore: RwSignal<Vec<String>>,
    /// Why a field was not saved, by its path (`intune.tenant_id`); shown under it.
    field_errors: RwSignal<Vec<(String, String)>>,
}

impl Co {
    fn loaded(&self) -> bool {
        self.view.with(Option::is_some)
    }

    /// Whether this packager may change the company's settings and templates; the folder's
    /// permissions decide. True until the company is read.
    fn writable(&self) -> bool {
        self.view.with(|v| v.as_ref().is_none_or(|v| v.writable))
    }

    /// The value at `path` (`branding.icon`) in company.toml, tracked.
    fn value(&self, path: &str) -> Option<Value> {
        self.view
            .with(|v| v.as_ref().and_then(|v| at(&v.config, path).cloned()))
    }

    fn text(&self, path: &str) -> String {
        self.value(path)
            .as_ref()
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    /// The text at `path` for a field's value: it changes only when that value does, so
    /// reading the company again leaves every other field (and what is typed in it) alone.
    fn field(self, path: &'static str) -> Memo<String> {
        Memo::new(move |_| self.text(path))
    }

    /// Writes `patch` into company.toml (`null` removes a key), for the field at `field`: a
    /// failure is said under that field (and noted under Activity), and a success clears
    /// what was said there.
    fn save_at(self, field: &'static str, patch: Value) {
        let Some(name) = self
            .view
            .with_untracked(|v| v.as_ref().map(|v| v.name.clone()))
        else {
            return;
        };
        spawn_local(async move {
            match api::call::<CompanyView>("company_save", json!({ "name": name, "patch": patch }))
                .await
            {
                Ok(v) => {
                    self.c.set_company(v);
                    self.set_error(field, None);
                }
                Err(e) => {
                    self.c.log(format!("Not saved: {e}"));
                    self.set_error(field, Some(format!("Not saved: {e}")));
                }
            }
        });
    }

    fn set_error(self, field: &str, error: Option<String>) {
        self.field_errors.update(|list| {
            list.retain(|(f, _)| f != field);
            if let Some(e) = error {
                list.push((field.to_string(), e));
            }
        });
    }

    /// What is said under the field at `field`, tracked.
    fn error(self, field: &str) -> Option<String> {
        self.field_errors.with(|list| {
            list.iter()
                .find(|(f, _)| f == field)
                .map(|(_, e)| e.clone())
        })
    }

    /// Rewrites the footprint ignore list.
    /// Saves `patterns` as the change to the list as this window read it (`was`): what was
    /// added and removed here goes onto the list as it is now, so a colleague's edit at the
    /// same time stays. The answer is the list as it is now, and the next `was`.
    fn save_ignore(self, patterns: Vec<String>) {
        let Some(name) = self
            .view
            .with_untracked(|v| v.as_ref().map(|v| v.name.clone()))
        else {
            return;
        };
        let was = self.ignore.get_untracked();
        spawn_local(async move {
            match api::call::<Vec<String>>(
                "company_ignore_set",
                json!({ "name": name, "patterns": patterns, "was": was }),
            )
            .await
            {
                Ok(kept) => self.ignore.set(kept),
                Err(e) => self.c.say(e),
            }
        });
    }
}

fn at<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(v, |v, k| v.get(k))
}

fn put_path(patch: &mut Value, path: &str, value: Value) {
    let mut cur = patch;
    let parts: Vec<&str> = path.split('.').collect();
    for (i, k) in parts.iter().enumerate() {
        if i + 1 == parts.len() {
            cur[*k] = value;
            return;
        }
        if !cur.get(*k).is_some_and(Value::is_object) {
            cur[*k] = json!({});
        }
        cur = &mut cur[*k];
    }
}

/// A patch that sets `path` to `value`.
fn patch_at(path: &str, value: Value) -> Value {
    let mut patch = json!({});
    put_path(&mut patch, path, value);
    patch
}

/// Trimmed text, or `null` (unset) when empty.
fn text_or_null(v: &str) -> Value {
    let t = v.trim();
    if t.is_empty() { Value::Null } else { t.into() }
}

#[component]
pub fn SettingsView() -> impl IntoView {
    let c = ctx();
    let info = move |f: fn(&crate::dto::AppInfo) -> String| {
        c.info.with(|i| i.as_ref().map(f).unwrap_or_default())
    };
    let co = Co {
        c,
        view: c.company,
        error: c.company_error,
        ignore: RwSignal::new(Vec::new()),
        field_errors: c.company_field_errors,
    };
    // The company as it is now; a field being edited keeps what it shows.
    c.load_company(true);
    // What was not taken belongs to fields that are gone with the view.
    on_cleanup(move || {
        c.company_field_errors.try_set(Vec::new());
    });
    // The ignore list of the active company; read again when another one becomes active
    // and when the window comes back.
    let active = Memo::new(move |_| {
        c.info
            .with(|i| i.as_ref().and_then(|i| i.settings.active_company.clone()))
    });
    let reads = StoredValue::new(0u64);
    Effect::new(move |was: Option<Option<String>>| {
        c.refreshed.track();
        let name = active.get();
        if was.as_ref().is_some_and(|w| *w != name) {
            co.ignore.set(Vec::new());
        }
        let n = reads.get_value() + 1;
        reads.set_value(n);
        if let Some(name) = name.clone() {
            spawn_local(async move {
                if let Ok(list) =
                    api::call::<Vec<String>>("company_ignore_get", json!({ "name": name })).await
                    && reads.try_get_value() == Some(n)
                {
                    co.ignore.try_set(list);
                }
            });
        }
        name
    });
    let tab = c.settings_tab;

    view! {
        <div class="view settings">
            <div class="wrap">
                <div class="panel-head" style="margin-bottom:10px"><h2>"Settings"</h2>
                    <p>"Yours in "<span class="mono">{move || info(|i| format!("{}\\settings.toml", i.settings_dir))}</span>
                        "; the company's in "<span class="mono">".adtwrap\\company.toml"</span>" in its folder."</p></div>
                {move || c.info.with(|i| i.as_ref().and_then(|i| i.settings_error.clone())).map(|e| view! {
                    <p class="err-text">{format!("settings.toml could not be read, so nothing is saved until it is fixed: {e}")}</p>
                })}
                <div class="tabs" role="tablist" aria-label="Settings" on:keydown=move |ev| crate::menu::tab_keys(&ev)>
                    {Tab::ALL.into_iter().map(|t| view! {
                        <button type="button" role="tab" id=format!("settings-tab-{}", t.key()) aria-controls="settings-panel"
                            tabindex=move || if tab.get() == t { "0" } else { "-1" }
                            aria-selected=move || (tab.get() == t).to_string()
                            on:click=move |_| tab.set(t)>{t.title()}</button>
                    }).collect_view()}
                </div>
                <div role="tabpanel" id="settings-panel" aria-labelledby=move || format!("settings-tab-{}", tab.get().key())>
                    {move || match tab.get() {
                        Tab::App => app_tab().into_any(),
                        Tab::Company => company_tab(co).into_any(),
                        Tab::Templates => crate::templates::tab(co.view, co.error).into_any(),
                        Tab::Test => test_tab().into_any(),
                        Tab::Toolkit => toolkit_tab(co).into_any(),
                        Tab::Publishing => publishing_tab(co).into_any(),
                    }}
                </div>
                <p class="hint">{move || info(|i| format!("adtwrap {} · {} on {}", i.version, i.user, i.machine))}</p>
            </div>
        </div>
    }
}

fn settings(c: Ctx) -> Settings {
    c.settings().unwrap_or_default()
}

/// A personal default for new packages (`[package_defaults]` in settings.toml), as text.
fn personal_text(c: Ctx, key: &str) -> String {
    c.info
        .with(|i| {
            i.as_ref().and_then(|i| {
                i.settings
                    .package_defaults
                    .get(key)
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
        })
        .unwrap_or_default()
}

// ------------------------------------------------------------------------------ App

/// What the build names packages by when settings do not say.
const DEFAULT_PATTERN: &str = "{vendor}_{name}_{version}_{arch}_{lang}_{rev}";

fn app_tab() -> impl IntoView {
    let c = ctx();
    let s = move || settings(c);
    let user = move || {
        c.info
            .with(|i| i.as_ref().map(|i| i.user.clone()).unwrap_or_default())
    };
    let example = move || {
        let lang = Some(personal_text(c, "lang"))
            .filter(|l| !l.trim().is_empty())
            .unwrap_or_else(|| "EN".into());
        let raw = s()
            .package_pattern
            .replace("{vendor}", "Igor Pavlov")
            .replace("{name}", "7-Zip")
            .replace("{version}", "24.09")
            .replace("{arch}", "x64")
            .replace("{lang}", &lang)
            .replace("{rev}", "01");
        // As the build names the package: anything but letters, digits and . - _ + becomes
        // one underscore, and underscores at the ends go.
        let mut out = String::with_capacity(raw.len());
        for ch in raw.chars() {
            let ch = if ch.is_alphanumeric() || matches!(ch, '.' | '-' | '_' | '+') {
                ch
            } else {
                '_'
            };
            if !(ch == '_' && out.ends_with('_')) {
                out.push(ch);
            }
        }
        out.trim_matches('_').to_string()
    };
    // A placeholder the build does not know is kept as text, and a pattern without
    // {version} gives every version of an app the same package name.
    let pattern_warning = move || {
        let p = s().package_pattern;
        let mut rest = p.as_str();
        let mut unknown = Vec::new();
        while let Some(i) = rest.find('{') {
            let tail = &rest[i..];
            let end = tail.find('}').map_or(tail.len(), |e| e + 1);
            let token = &tail[..end];
            if ![
                "{vendor}",
                "{name}",
                "{version}",
                "{arch}",
                "{lang}",
                "{rev}",
            ]
            .contains(&token)
            {
                unknown.push(token.to_string());
            }
            rest = &tail[end..];
        }
        if !unknown.is_empty() {
            Some(format!("Not a placeholder: {}.", unknown.join(", ")))
        } else if !p.contains("{version}") {
            Some(
                "Without {version}, every version of an app gets the same package name."
                    .to_string(),
            )
        } else {
            None
        }
    };
    let theme = move || s().appearance.theme;
    let personal = move |key: &'static str, label: &'static str, placeholder: Signal<String>| {
        view! {
            <div class="field"><label>{label}</label>
                <input type="text" aria-label=label placeholder=placeholder
                    prop:value=move || personal_text(c, key)
                    on:change=move |ev| c.patch_settings(json!({ "package_defaults": { key: text_or_null(&event_target_value(&ev)) } })) />
            </div>
        }
    };
    view! {
        <section class="group">
            <h3>"Appearance"</h3>
            <div class="grid">
                <div class="field"><label>"Theme"</label>
                    <select aria-label="Theme" on:change=move |ev| c.patch_settings(json!({ "appearance": { "theme": event_target_value(&ev) } }))>
                        <option value="system" selected=move || theme() == "system">"System"</option>
                        <option value="light" selected=move || theme() == "light">"Light"</option>
                        <option value="dark" selected=move || theme() == "dark">"Dark"</option>
                    </select></div>
            </div>
        </section>
        <section class="group">
            <h3>"Starting"</h3>
            <label class="toggle"><input type="checkbox" prop:checked=move || s().startup.reopen_last
                on:change=move |ev| c.patch_settings(json!({ "startup": { "reopen_last": event_target_checked(&ev) } })) />
                <span>"Open the last package again"<small>"On start, the package that was open when adtwrap closed opens on the step it was on. A package you closed yourself is not reopened."</small></span></label>
        </section>
        <section class="group">
            <h3>"New packages"</h3>
            <div class="grid">
                {personal("author", "Author", Signal::derive(move || format!("Built-in: {}", user())))}
                {personal("lang", "Language", Signal::derive(|| "Built-in: EN".to_string()))}
            </div>
            <p class="note">"Used for packages you create. A template that sets them wins over these."</p>
        </section>
        <section class="group">
            <h3>"Package naming"</h3>
            <div class="grid">
                <div class="field wide"><label>"Pattern"</label>
                    <input type="text" class="mono" aria-label="Pattern" prop:value=move || s().package_pattern
                        on:change=move |ev| {
                            // An empty pattern would name every package nothing: it goes back to the built-in one.
                            let p = event_target_value(&ev);
                            let p = if p.trim().is_empty() { DEFAULT_PATTERN.to_string() } else { p };
                            c.patch_settings(json!({ "package_pattern": p }))
                        } /></div>
            </div>
            <p class="from-note" style="color:var(--muted);margin:8px 0 0">"Example: "<span class="mono">{example}</span></p>
            <p class="note">"Placeholders: {vendor} {name} {version} {arch} {lang} {rev}. Any character but a letter, a digit or . - _ + becomes _. Empty is the built-in pattern."</p>
            {move || pattern_warning().map(|w| view! { <p class="warn-text" role="note">{w}</p> })}
        </section>
    }
}

// ------------------------------------------------------------------------------ Company

fn companies() -> impl IntoView {
    let c = ctx();
    let s = move || settings(c);
    let remove_now = move |name: String| {
        let active = c
            .info
            .with_untracked(|i| i.as_ref().and_then(|i| i.settings.active_company.clone()));
        spawn_local(async move {
            // Its package goes first: once the company is forgotten, nothing of it can be
            // saved.
            if active.as_deref() == Some(name.as_str()) && !c.close_package().await {
                return;
            }
            match api::call::<Settings>("company_remove", json!({ "name": name })).await {
                Ok(s) => {
                    c.set_settings(s);
                    c.index.set(None);
                    c.selected.set(None);
                    c.load_index(false);
                }
                Err(e) => c.fail(e),
            }
        });
    };
    let remove = move |name: String, root: String| {
        let active = c.info.with_untracked(|i| {
            i.as_ref()
                .is_some_and(|i| i.settings.active_company.as_deref() == Some(name.as_str()))
        });
        let running = c
            .busy()
            .filter(|_| active)
            .map(|what| {
                format!(
                    "\n\n{what} is still running; its result is then only noted under Activity."
                )
            })
            .unwrap_or_default();
        c.confirm_danger(
            format!("Remove {name}"),
            format!("adtwrap forgets the company. Its folder {root} and the packages in it are left as they are; Find companies in a folder brings it back.{running}"),
            "Remove",
            move || remove_now(name.clone()),
        );
    };
    let rows = move || {
        let s = s();
        let active = s.active_company.clone();
        s.companies.into_iter().map(|co| {
            let (n1, n2, root) = (co.name.clone(), co.name.clone(), co.root.clone());
            let is_active = active.as_deref() == Some(co.name.as_str());
            view! {
                <tr>
                    <td><b>{co.name.clone()}</b>{is_active.then(|| view! { " " <span class="badge ok">"active"</span> })}</td>
                    <td class="mono">{co.root.clone()}</td>
                    <td style="white-space:nowrap">
                        {(!is_active).then(|| view! {
                            <button class="btn small" type="button" title="Make it the active company; its settings are shown below"
                                on:click=move |_| c.use_company(n1.clone(), false)>"Use"</button>
                            " "
                        })}
                        <button class="btn small danger" type="button" title="Forget the company; the folder is left alone"
                            on:click=move |_| remove(n2.clone(), root.clone())>"Remove"</button>
                    </td>
                </tr>
            }
        }).collect_view()
    };
    view! {
        <section class="group">
            <h3>"Companies"</h3>
            {pending_line()}
            <div class="tablewrap"><table class="list">
                <thead><tr><th>"Name"</th><th>"Root folder"</th><th></th></tr></thead>
                <tbody>{rows}</tbody>
            </table></div>
            <div class="row-actions">
                <button class="btn" type="button" on:click=move |_| c.modal.set(Modal::FindCompanies { folder: None })>"Find companies in a folder…"</button>
                <button class="btn" type="button" on:click=move |_| c.modal.set(Modal::CreateCompany)>"Create a new company…"</button>
            </div>
        </section>
    }
}

/// "2 new companies in \\server\Packaging": companies colleagues set up in the folders this
/// packager found companies in, not added here yet. Read when the tab opens and when the
/// company list changes.
fn pending_line() -> impl IntoView {
    let c = ctx();
    let pending = RwSignal::new(Vec::<FoundCompany>::new());
    let known = Memo::new(move |_| {
        c.info.with(|i| {
            i.as_ref()
                .map(|i| {
                    i.settings
                        .companies
                        .iter()
                        .map(|c| c.root.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    });
    let reads = StoredValue::new(0u32);
    Effect::new(move |_| {
        // Read, not only tracked, so the list is worked out again when it changes; and
        // again when the window comes back, for companies colleagues set up meanwhile.
        known.with(|_| ());
        c.refreshed.track();
        let n = reads.get_value() + 1;
        reads.set_value(n);
        spawn_local(async move {
            let r = api::call::<Vec<FoundCompany>>("companies_pending", api::None {}).await;
            // An older answer is dropped.
            if reads.try_get_value() == Some(n) {
                pending.try_set(r.unwrap_or_default());
            }
        });
    });
    // By the folder they are in: one line for each.
    let lines = move || {
        let roots = settings(c).company_roots;
        pending.with(|list| {
            roots
                .into_iter()
                .filter_map(|root| {
                    let lower = root.trim_end_matches('\\').to_lowercase();
                    let n = list
                        .iter()
                        .filter(|f| {
                            let f = f.root_text.to_lowercase();
                            f == lower || f.starts_with(&format!("{lower}\\"))
                        })
                        .count();
                    (n > 0).then_some((root, n))
                })
                .collect::<Vec<_>>()
        })
    };
    move || {
        lines()
            .into_iter()
            .map(|(root, n)| {
                let text = match n {
                    1 => format!("1 new company in {root}"),
                    n => format!("{n} new companies in {root}"),
                };
                view! {
                    <p class="note gap-below inline-row">
                        <span>{text}</span>
                        <button class="btn small" type="button"
                            on:click=move |_| c.modal.set(Modal::FindCompanies { folder: Some(root.clone()) })>"Show companies…"</button>
                    </p>
                }
            })
            .collect_view()
    }
}

/// A text field of company.toml at `path`, saved when left.
fn company_text(
    co: Co,
    path: &'static str,
    label: &'static str,
    mono: bool,
    hint: &'static str,
) -> impl IntoView {
    company_text_checked(co, path, label, mono, hint, |_| Ok(()))
}

/// Like [`company_text`]; what `check` refuses is said under the field and not saved, and
/// the field keeps what was typed so it can be put right.
fn company_text_checked(
    co: Co,
    path: &'static str,
    label: &'static str,
    mono: bool,
    hint: &'static str,
    check: fn(&str) -> Result<(), String>,
) -> impl IntoView {
    let id = format!("co-{}", path.replace('.', "-"));
    let error_id = format!("{id}-error");
    let described = error_id.clone();
    let save = move |text: String| {
        let t = text.trim();
        match (t.is_empty(), check(t)) {
            (false, Err(why)) => co.set_error(path, Some(why)),
            _ => co.save_at(path, patch_at(path, text_or_null(&text))),
        }
    };
    let value = co.field(path);
    view! {
        <div class="field"><label for=id.clone()>{label}</label>
            <input type="text" id=id data-co-path=path class:mono=mono class:invalid=move || co.error(path).is_some()
                aria-invalid=move || co.error(path).is_some().to_string()
                aria-describedby=move || co.error(path).is_some().then(|| described.clone())
                prop:value=value
                on:change=move |ev| save(event_target_value(&ev)) />
            {move || co.error(path).map(|e| view! { <span class="field-error" id=error_id.clone() role="alert">{e}</span> })}
            {(!hint.is_empty()).then(|| view! { <span class="inherit">{hint}</span> })}
        </div>
    }
}

/// An Intune tenant: its directory ID (a GUID) or one of its domain names, as the
/// sign-in takes it.
fn check_tenant(t: &str) -> Result<(), String> {
    if is_guid(t) || is_domain(t) {
        Ok(())
    } else {
        Err("Not a tenant: give the directory ID (a GUID such as 0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0) or a domain of the tenant (contoso.onmicrosoft.com).".into())
    }
}

/// An app registration's client ID, which is a GUID.
fn check_client(t: &str) -> Result<(), String> {
    if is_guid(t) {
        Ok(())
    } else {
        Err("Not a client ID: the Application (client) ID on the app registration's overview page, a GUID such as 0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0.".into())
    }
}

/// Five groups of hex digits, 8-4-4-4-12.
fn is_guid(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts
            .iter()
            .all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// A domain name with at least one dot, as the sign-in accepts one.
fn is_domain(s: &str) -> bool {
    s.len() <= 253
        && s.contains('.')
        && s.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// Why the settings and templates of the company in `root` cannot be changed.
pub(crate) fn why_read_only(root: &str, linked: bool) -> String {
    if linked {
        format!(
            "{root}\\.adtwrap is a link, and adtwrap does not write through links, so the company's settings and templates are read-only. Replace the link with the folder itself to change them."
        )
    } else {
        format!(
            "You do not have write access to {root}\\.adtwrap, so the company's settings and templates are read-only for you."
        )
    }
}

/// The one line a company tab shows when the company's folder does not let this packager
/// change it.
pub(crate) fn read_only_note(view: RwSignal<Option<CompanyView>>) -> impl IntoView {
    move || {
        view.with(|v| {
            v.as_ref().filter(|v| !v.writable).map(|v| {
                let text = why_read_only(&v.root, v.linked);
                view! { <p class="warn-text gap-below-12" role="note">{text}</p> }
            })
        })
    }
}

/// The lines at the top of a tab with company settings: why they cannot be changed here,
/// and that a colleague changed a field being edited.
fn company_notes(co: Co) -> impl IntoView {
    let c = co.c;
    view! {
        {read_only_note(co.view)}
        {move || c.company_newer.get().then(|| view! {
            <p class="note conflict-line co-newer" role="status">
                <span>"A colleague changed the field you are editing. Leaving the field saves what you typed over theirs; Reload shows theirs."</span>
                // The field being edited keeps the focus, so leaving it does not save it first.
                <button class="btn small" type="button" on:mousedown=|ev| ev.prevent_default() on:click=move |_| {
                    c.company_field_errors.set(Vec::new());
                    c.load_company(false);
                }>"Reload"</button>
            </p>
        })}
    }
}

/// The company's reviewers, whose signed approvals count, and the certificate the user would
/// sign with. The certificate is outside the lock: a reviewer need not be able to change the
/// company's settings.
fn reviewers(co: Co) -> impl IntoView {
    const FIELD: &str = "reviewers";
    let name = RwSignal::new(String::new());
    let account = RwSignal::new(String::new());
    let certificate = RwSignal::new(String::new());
    let mine = RwSignal::new(None::<Result<(String, String, String), String>>);
    let making = RwSignal::new(false);
    let list = Memo::new(move |_| {
        let s = |r: &Value, k: &str| r[k].as_str().unwrap_or_default().to_string();
        co.value(FIELD)
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .map(|r| (s(r, "name"), s(r, "account"), s(r, "certificate_sha256")))
            .collect::<Vec<_>>()
    });
    let call = move |command: &'static str, mut args: Value| {
        let Some(company) = co
            .view
            .with_untracked(|v| v.as_ref().map(|v| v.name.clone()))
        else {
            return;
        };
        args["name"] = json!(company);
        spawn_local(async move {
            match api::call::<CompanyView>(command, args).await {
                Ok(v) => {
                    co.c.set_company(v);
                    co.set_error(FIELD, None);
                    if command == "reviewer_add" {
                        for f in [name, account, certificate] {
                            f.try_set(String::new());
                        }
                    }
                }
                Err(e) => co.set_error(FIELD, Some(e)),
            }
        });
    };
    let make = move |_| {
        making.set(true);
        spawn_local(async move {
            let r = api::call::<Value>("reviewer_certificate", json!({})).await;
            making.try_set(false);
            let s = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
            mine.try_set(Some(
                r.map(|v| (s(&v, "account"), s(&v, "sha256"), s(&v, "expires"))),
            ));
        });
    };
    let input = |id: &'static str, label: &'static str, value: RwSignal<String>| {
        view! {
            <div class="field"><label for=id>{label}</label>
                <input id=id type="text" prop:value=move || value.get()
                    on:input=move |ev| value.set(event_target_value(&ev)) /></div>
        }
    };
    view! {
        <h4>"Reviewers"</h4>
        {move || list.get().is_empty().then(|| view! { <p class="note">"None. Where an approval is required, nothing can be published until there is one."</p> })}
        <fieldset class="lock" prop:disabled=move || !co.writable()>
            <dl class="kv">
                {move || list.get().into_iter().map(|(n, a, cert)| {
                    let label = format!("Remove {n}");
                    let args = json!({ "certificate": cert.clone() });
                    view! {
                        <dt>{n}</dt>
                        <dd>{a}" "<span class="mono">{cert}</span>" "
                            <button class="btn small" type="button" aria-label=label
                                title="What was approved with this certificate no longer counts"
                                on:click=move |_| call("reviewer_remove", args.clone())>"Remove"</button></dd>
                    }
                }).collect_view()}
            </dl>
            <div class="grid mt-12">
                {input("reviewer-name", "Name", name)}
                {input("reviewer-account", "Windows account (DOMAIN\\user)", account)}
                <div class="field wide"><label for="reviewer-certificate">"Certificate (SHA-256)"</label>
                    <input id="reviewer-certificate" type="text" class="mono" prop:value=move || certificate.get()
                        on:input=move |ev| certificate.set(event_target_value(&ev)) />
                    {move || co.error(FIELD).map(|e| view! { <span class="field-error" role="alert">{e}</span> })}
                    <span class="inherit">"As the reviewer sees it under My certificate. Check it with the reviewer themselves before adding it."</span></div>
            </div>
            <div class="row-actions">
                <button class="btn" type="button" on:click=move |_| call("reviewer_add", json!({
                    "reviewer": name.get_untracked(),
                    "account": account.get_untracked(),
                    "certificate": certificate.get_untracked(),
                }))>"Add reviewer"</button>
            </div>
        </fieldset>
        <div class="row-actions">
            <button class="btn" type="button" prop:disabled=move || making.get() on:click=make
                title="Makes a certificate in your own Windows certificate store the first time">
                {move || if making.get() { "Reading…" } else { "My certificate" }}</button>
        </div>
        {move || mine.get().map(|r| match r {
            Ok((account, sha, expires)) => view! {
                <dl class="kv">
                    <dt>"Account"</dt><dd class="mono">{account}</dd>
                    <dt>"Certificate"</dt><dd class="mono">{sha}</dd>
                    <dt>"Expires"</dt><dd>{expires}</dd>
                </dl>
                <p class="note">"Give the account and the certificate to whoever keeps the list. The key stays on this computer and cannot be exported."</p>
            }.into_any(),
            Err(e) => view! { <p class="err-text" role="alert">{e}</p> }.into_any(),
        })}
    }
}

/// What the company tabs show without a company: why, or the error loading it.
fn no_company(co: Co) -> impl IntoView {
    view! {
        <section class="group">
            {move || match co.error.get() {
                Some(e) => view! { <p class="err-text">{e}</p> }.into_any(),
                None => view! { <p class="note">"Find or create a company first: its settings live in its folder."</p> }.into_any(),
            }}
        </section>
    }
}

fn company_tab(co: Co) -> impl IntoView {
    let saved_in = move || {
        co.view.with(|v| {
            v.as_ref()
                .map(|v| format!("{}\\.adtwrap\\company.toml", v.root))
        })
    };
    view! {
        {companies()}
        <Show when=move || co.loaded() fallback=move || no_company(co)>
            {company_notes(co)}
            <p class="hint gap-below-12">"The active company's settings, saved in "<span class="mono">{saved_in}</span>
                " as each field is left. Passwords and tokens are never stored there. CompanyName, branding, the Active Setup prefix and what new packages start with are part of a template: see Templates."</p>
            <fieldset class="lock" prop:disabled=move || !co.writable()>
                <section class="group"><h3>"The company"</h3><div class="grid">
                    {company_text(co, "name", "Name in adtwrap", false,
                        "The name every packager who joins this folder gets for the company. It does not rename the company for packagers who already added it.")}
                </div></section>
                {ignore_list(co)}
            </fieldset>
        </Show>
    }
}

/// `.adtwrap\footprint-ignore.txt` as a list: what no package's footprint counts.
fn ignore_list(co: Co) -> impl IntoView {
    let new = RwSignal::new(String::new());
    let add = move || {
        let p = new.get_untracked().trim().to_string();
        if p.is_empty() {
            return;
        }
        let mut list = co.ignore.get_untracked();
        list.push(p);
        co.save_ignore(list);
        new.set(String::new());
    };
    let row = move |pattern: String| {
        let p = pattern.clone();
        let remove_label = format!("Stop ignoring {pattern}");
        view! {
            <tr>
                <td class="mono">{pattern}</td>
                <td style="width:1%"><button class="x" type="button" aria-label=remove_label.clone() title=remove_label
                    on:click=move |_| {
                        // Saved for every packager at once; the toast's Undo saves it back.
                        let was = co.ignore.get_untracked();
                        let mut list = was.clone();
                        list.retain(|x| *x != p);
                        co.save_ignore(list);
                        let p2 = p.clone();
                        co.c.say_undo_with(format!("{p} is no longer ignored"), move || {
                            let mut now = co.ignore.get_untracked();
                            if let Some(at) = was.iter().position(|x| *x == p2)
                                && !now.contains(&p2)
                            {
                                now.insert(at.min(now.len()), p2.clone());
                                co.save_ignore(now);
                            }
                        });
                    }>"✕"</button></td>
            </tr>
        }
    };
    view! {
        <section class="group"><h3>"Footprint ignore list"</h3>
            <p class="note gap-below">"Entries a test's footprint leaves out for every package of this company: what Windows changes on its own, shared runtimes. "
                <span class="mono">"file:"</span>", "<span class="mono">"registry:"</span>", "<span class="mono">"service:"</span>" and the like in front limit a pattern to one kind; "
                <span class="mono">"*"</span>" is any run of characters. Kept in "<span class="mono">".adtwrap\\footprint-ignore.txt"</span>"."</p>
            <div class="tablewrap"><table class="list">
                <tbody><For each=move || co.ignore.get() key=|p: &String| p.to_ascii_lowercase() children=row /></tbody>
            </table></div>
            <Show when=move || co.ignore.with(Vec::is_empty)>
                <p class="note">"Nothing yet. "<span class="mono">"Ignore for the company"</span>" on a test's footprint adds a line here."</p>
            </Show>
            <div class="row-actions">
                <input type="text" class="mono" style="flex:1;min-width:240px" aria-label="Pattern to ignore"
                    placeholder="registry:HKLM\\SOFTWARE\\Microsoft\\Windows Defender\\*"
                    prop:value=new on:input=move |ev| new.set(event_target_value(&ev))
                    on:keydown=move |ev| if ev.key() == "Enter" { add() } />
                <button class="btn small" type="button" on:click=move |_| add()>"+ Pattern"</button>
            </div>
        </section>
    }
}

// ------------------------------------------------------------------------------ Template fields

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    /// A select of (value, label); `true`/`false` are saved as switches.
    Choice(&'static [(&'static str, &'static str)]),
    /// Whole numbers, comma separated.
    Ints,
    /// Words, comma separated.
    Words,
    Number,
    Text,
}

/// A field of a template, with what applies when it is not set.
#[derive(Clone, Copy)]
pub(crate) struct Spec {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub built_in: &'static str,
}

pub(crate) const ON_OFF: &[(&str, &str)] = &[("true", "On"), ("false", "Off")];

/// A default as the field shows it.
pub(crate) fn shown(v: &Value, kind: Kind) -> String {
    match (v, kind) {
        (Value::Bool(b), Kind::Choice(_)) => b.to_string(),
        (Value::Array(a), _) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(", "),
        (Value::String(s), _) => s.clone(),
        (Value::Null, _) => String::new(),
        (other, _) => other.to_string(),
    }
}

/// The typed text as the value to save; `null` when empty, an error when it does not fit.
pub(crate) fn parsed(text: &str, kind: Kind) -> Result<Value, String> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(Value::Null);
    }
    let parts = || t.split(',').map(str::trim).filter(|p| !p.is_empty());
    match kind {
        Kind::Choice(_) => Ok(match t {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            other => other.into(),
        }),
        Kind::Ints => parts()
            .map(|p| {
                p.parse::<i64>()
                    .map_err(|_| format!("{p} is not a whole number"))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(|v| json!(v)),
        Kind::Words => Ok(json!(parts().collect::<Vec<_>>())),
        Kind::Number => t
            .parse::<u32>()
            .map(|n| json!(n))
            .map_err(|_| format!("{t} is not a whole number")),
        Kind::Text => Ok(t.into()),
    }
}

// ------------------------------------------------------------------------------ Test and sandbox

fn test_tab() -> impl IntoView {
    let c = ctx();
    let s = move || settings(c);
    let t = move || s().test;
    let choices = c.test_choices;
    let info = move |f: fn(&crate::dto::AppInfo) -> String| {
        c.info.with(|i| i.as_ref().map(f).unwrap_or_default())
    };
    // A default changes the Test step's choice as well, so the next run uses it.
    let set_text = move |key: &'static str, v: String| {
        match key {
            "place" => choices.place.set(v.clone()),
            "sequence" => choices.sequence.set(v.clone()),
            _ => choices.mode.set(v.clone()),
        }
        c.patch_settings(json!({ "test": { key: v } }));
    };
    let set_flag = move |key: &'static str, on: bool| {
        match key {
            "network" => choices.network.set(on),
            "footprint" => choices.footprint.set(on),
            _ => choices.keep_open.set(on),
        }
        c.patch_settings(json!({ "test": { key: on } }));
    };
    let flag = move |key: &'static str, label: &'static str, help: &'static str| {
        let on = move || {
            let t = t();
            match key {
                "network" => t.network,
                "footprint" => t.footprint,
                _ => t.keep_open,
            }
        };
        view! {
            <label class="toggle"><input type="checkbox" prop:checked=on
                on:change=move |ev| set_flag(key, event_target_checked(&ev)) />
                <span>{label}<small>{help}</small></span></label>
        }
    };
    // Why the memory typed was not taken; the setting keeps its last good value.
    let memory_error = RwSignal::new(None::<String>);
    let set_sandbox = move |v: String| {
        c.patch_settings(json!({ "paths": { "sandbox": text_or_null(&v) } }));
    };
    view! {
        <section class="group">
            <h3>"Test defaults"</h3>
            <p class="note" style="margin:0 0 10px">"What the Test step and Build and test start with. Each can still be changed there for the package open."</p>
            <div class="grid">
                <div class="field"><label>"Where"</label>
                    <select aria-label="Where" on:change=move |ev| set_text("place", event_target_value(&ev))>
                        <option value="sandbox" selected=move || t().place == "sandbox">"Windows Sandbox"</option>
                        <option value="local" selected=move || t().place == "local">"This machine"</option>
                    </select></div>
                <div class="field"><label>"Steps"</label>
                    <select aria-label="Steps" on:change=move |ev| set_text("sequence", event_target_value(&ev))>
                        {TEST_SEQUENCES.iter().map(|(v, l)| view! { <option value=*v selected=move || t().sequence == *v>{*l}</option> }).collect_view()}
                    </select></div>
                <div class="field"><label>"Deploy mode"</label>
                    <select aria-label="Deploy mode" on:change=move |ev| set_text("mode", event_target_value(&ev))>
                        {["Silent", "Interactive", "NonInteractive"].into_iter().map(|m| view! { <option value=m selected=move || t().mode == m>{m}</option> }).collect_view()}
                    </select></div>
            </div>
            <div class="toggles mt-12">
                {flag("footprint", "Check for leftovers", "Records what every step changes; an uninstall that leaves something behind fails.")}
                {flag("keep_open", "Keep the sandbox open", "Look around after the run.")}
            </div>
            <div class="field mt-12">
                <label>"Also check"</label>
                <div class="checks">{TEST_CHECKS.iter().map(|(v, l, help)| view! {
                    <label class="toggle"><input type="checkbox"
                        prop:checked=move || t().checks.iter().any(|x| x == v)
                        on:change=move |ev| {
                            let on = event_target_checked(&ev);
                            let mut list = t().checks;
                            list.retain(|x| x != v);
                            if on { list.push(v.to_string()); }
                            choices.checks.set(list.clone());
                            c.patch_settings(json!({ "test": { "checks": list } }));
                        } />
                        <span>{*l}<small>{*help}</small></span></label>
                }).collect_view()}</div>
            </div>
        </section>
        <section class="group">
            <h3>"Windows Sandbox"</h3>
            <div class="grid">
                <div class="field wide"><label>"Work folder"</label>
                    <div class="inline-row">
                        <input type="text" class="mono" aria-label="Windows Sandbox work folder" style="flex:1"
                            placeholder=move || info(|i| i.sandbox_default.clone())
                            prop:value=move || s().paths.sandbox.unwrap_or_default()
                            on:change=move |ev| set_sandbox(event_target_value(&ev)) />
                        <button class="btn" type="button" on:click=move |_| {
                            spawn_local(async move {
                                if let Ok(Some(p)) = api::call::<Option<String>>("pick_folder", api::None {}).await {
                                    set_sandbox(p);
                                }
                            });
                        }>"Browse…"</button>
                    </div>
                    <span class="inherit">"Each test run copies the package here. A local folder outside AppData: Windows Sandbox cannot map folders from AppData or a network share. Empty means the default shown."</span>
                </div>
                <div class="field"><label for="sandbox-memory">"Memory (MB)"</label>
                    <input type="number" id="sandbox-memory" min="2048" step="1024"
                        class:invalid=move || memory_error.with(Option::is_some)
                        aria-invalid=move || memory_error.with(Option::is_some).to_string()
                        prop:value=move || s().sandbox.memory_mb.to_string()
                        on:change=move |ev| {
                            // A number field gives no text at all for what is not a number.
                            match event_target_value(&ev).trim().parse::<u32>() {
                                Ok(mb) if mb >= 2048 => {
                                    memory_error.set(None);
                                    c.patch_settings(json!({ "sandbox": { "memory_mb": mb } }));
                                }
                                Ok(mb) => memory_error.set(Some(format!("Not taken: {mb} MB is too little; Windows Sandbox needs 2048 MB or more"))),
                                Err(_) => memory_error.set(Some("Not taken: give the memory as a whole number of megabytes, 2048 or more".into())),
                            }
                        } />
                    {move || memory_error.get().map(|e| view! { <span class="field-error" role="alert">{e}</span> })}
                    <span class="inherit">"Windows Sandbox gives 4096 MB unless told otherwise. It always uses all of this computer's processors."</span>
                </div>
                <div class="field wide">
                    {flag("network", "Network access", "Off by default, so a test proves the package needs nothing from the network.")}
                </div>
                <div class="field wide">
                    <label><input type="checkbox" aria-label="Turn off Smart App Control in Windows Sandbox"
                        prop:checked=move || s().sandbox.smart_app_control_off
                        on:change=move |ev| c.patch_settings(json!({ "sandbox": { "smart_app_control_off": event_target_checked(&ev) } })) />
                        " Turn off Smart App Control in Windows Sandbox"</label>
                    <span class="inherit">"In a new sandbox Smart App Control checks every unsigned installer with the cloud first, which makes each MSI wait about two minutes without network. Managed computers usually have it off. Only the sandbox is changed, never this computer."</span>
                </div>
            </div>
        </section>
    }
}

// ------------------------------------------------------------------------------ Toolkit

fn toolkit_tab(co: Co) -> impl IntoView {
    let c = ctx();
    let s = move || settings(c);
    // The version the company builds with, when it has set one: it wins over the
    // packager's own default.
    let company_version = Memo::new(move |_| c.company_choices().psadt().map(str::to_string));
    let info = move |f: fn(&crate::dto::AppInfo) -> String| {
        c.info.with(|i| i.as_ref().map(f).unwrap_or_default())
    };
    let fetching = RwSignal::new(false);
    let fetch = move |_| {
        fetching.set(true);
        spawn_local(async move {
            match api::call::<String>("acquire_toolkit", api::None {}).await {
                Ok(m) => {
                    c.say(m);
                    c.load_info();
                }
                Err(e) => c.say(e),
            }
            fetching.set(false);
        });
    };
    // The versions there are (cached, local module), the packager's own and the company's,
    // newest first, with what each is.
    let known = move || {
        let (cached, local) = c.info.with(|i| {
            i.as_ref()
                .map(|i| (i.psadt_cached.clone(), i.psadt_local.clone()))
                .unwrap_or_default()
        });
        let mut all: Vec<String> = cached.iter().chain(local.iter()).cloned().collect();
        all.push(s().psadt.default_version);
        all.extend(company_version.get());
        all.retain(|v| !v.trim().is_empty());
        all.sort_by(|a, b| crate::start::natural(b, a));
        all.dedup();
        all.into_iter()
            .map(|v| {
                let mut tags = Vec::new();
                if local.contains(&v) {
                    tags.push("local module");
                }
                if cached.contains(&v) {
                    tags.push("cached");
                }
                let label = if tags.is_empty() {
                    v.clone()
                } else {
                    format!("{v} ({})", tags.join(", "))
                };
                (v, label)
            })
            .collect::<Vec<_>>()
    };
    // The packager's own default; the company's version, when it has one, is shown instead.
    let versions = move || {
        let current = company_version
            .get()
            .unwrap_or_else(|| s().psadt.default_version);
        known()
            .into_iter()
            .map(|(v, label)| {
                let selected = v == current;
                view! { <option value=v prop:selected=selected>{label}</option> }
            })
            .collect_view()
    };
    let company_versions = move || {
        let current = company_version.get();
        known()
            .into_iter()
            .map(|(v, label)| {
                let selected = current.as_deref() == Some(v.as_str());
                view! { <option value=v prop:selected=selected>{label}</option> }
            })
            .collect_view()
    };
    let source = move || s().psadt.source;
    let set_company_version = move |ev: leptos::ev::Event| {
        co.save_at(
            "psadt_version",
            json!({ "psadt_version": text_or_null(&event_target_value(&ev)) }),
        );
    };
    view! {
        {company_notes(co)}
        <section class="group">
            <h3>"PSAppDeployToolkit"</h3>
            <div class="grid">
                <div class="field" style="grid-column:span 2"><label>"Source"</label>
                    <select aria-label="Source" on:change=move |ev| c.patch_settings(json!({ "psadt": { "source": event_target_value(&ev) } }))>
                        <option value="auto" selected=move || source() == "auto">"Auto: cache, local module, then verified download"</option>
                        <option value="local-module" selected=move || source() == "local-module">"Local module only (offline)"</option>
                        <option value="download" selected=move || source() == "download">"Verified download"</option>
                    </select></div>
                <div class="field"><label for="psadt-version">"Default version"
                        {move || company_version.get().is_some().then(|| view! { " " <span class="badge from">"Set for the company"</span> })}</label>
                    <select id="psadt-version" prop:disabled=move || company_version.get().is_some()
                        on:change=move |ev| c.patch_settings(json!({ "psadt": { "default_version": event_target_value(&ev) } }))>
                        {versions}
                    </select>
                    <span class="inherit">{move || match company_version.get() {
                        Some(_) => "The company builds every package with this version.".to_string(),
                        None => "Yours: the company leaves the version to each packager.".to_string(),
                    }}</span>
                </div>
                <Show when=move || co.loaded()>
                    <fieldset class="lock" prop:disabled=move || !co.writable()>
                        <div class="field"><label for="co-psadt-version">"For the company"</label>
                            <select id="co-psadt-version" data-co-path="psadt_version" on:change=set_company_version>
                                <option value="" prop:selected=move || company_version.get().is_none()>"Each packager decides"</option>
                                {company_versions}
                            </select>
                            {move || co.error("psadt_version").map(|e| view! { <span class="field-error" role="alert">{e}</span> })}
                            <span class="inherit">"A version set here is the one every packager's builds use."</span>
                        </div>
                    </fieldset>
                </Show>
            </div>
            <div class="row-actions">
                <button class="btn small" type="button" prop:disabled=fetching on:click=fetch>
                    {move || if fetching.get() { "Fetching…" } else { "Fetch the default version now" }}</button>
            </div>
        </section>
        <section class="group">
            <h3>"Cache"</h3>
            <div class="grid">
                <div class="field wide"><label>"PSADT cache"</label>
                    <input type="text" class="mono" aria-label="PSADT cache" placeholder=move || info(|i| i.cache_dir.clone())
                        prop:value=move || s().paths.psadt_cache.unwrap_or_default()
                        on:change=move |ev| c.patch_settings(json!({ "paths": { "psadt_cache": text_or_null(&event_target_value(&ev)) } })) />
                    <span class="inherit">{move || info(|i| format!("Verified toolkit versions are kept here. Empty means {}.", i.cache_dir))}</span>
                    // A mapped drive cannot be told from a local one here; a UNC path can.
                    {move || {
                        let p = s().paths.psadt_cache.unwrap_or_default();
                        (p.starts_with("\\\\") || p.starts_with("//")).then(|| view! {
                            <span class="warn-text field-note" role="note">"The cache is meant to be each packager's own. On a share, one packager fetching the toolkit can break a build someone else is running."</span>
                        })
                    }}
                </div>
            </div>
        </section>
    }
}

// ------------------------------------------------------------------------------ Publishing

fn publishing_tab(co: Co) -> impl IntoView {
    let c = ctx();
    let s = move || settings(c);
    // A tool's switch is the packager's own choice, unless the company has made it for
    // everyone; who may change the company's settings sets or clears that below it.
    let feature = move |key: &'static str, label: &'static str, hint: &'static str| {
        let path = match key {
            "intune" => "features.intune",
            "sccm" => "features.sccm",
            _ => "features.workspaceone",
        };
        let company = Memo::new(move |_| c.company_choices().features.get(key));
        let on = Memo::new(move |_| company.get().unwrap_or_else(|| s().features.get(key)));
        let id = format!("co-features-{key}");
        let set = move |ev: leptos::ev::Event| {
            let v = match event_target_value(&ev).as_str() {
                "on" => Value::Bool(true),
                "off" => Value::Bool(false),
                _ => Value::Null,
            };
            co.save_at(path, json!({ "features": { key: v } }));
        };
        view! {
            <div class="tool-choice">
                <label class="toggle"><input type="checkbox" prop:checked=on prop:disabled=move || company.get().is_some()
                    on:change=move |ev| c.patch_settings(json!({ "features": { key: event_target_checked(&ev) } })) />
                    <span>{label}
                        {move || company.get().is_some().then(|| view! { " " <span class="badge from">"Set for the company"</span> })}
                        <small>{hint}</small></span></label>
                <Show when=move || co.loaded()>
                    <fieldset class="lock" prop:disabled=move || !co.writable()>
                        <div class="field company-choice"><label for=id.clone()>"For the company"</label>
                            <select id=id.clone() data-co-path=path on:change=set>
                                <option value="" prop:selected=move || company.get().is_none()>"Each packager decides"</option>
                                <option value="on" prop:selected=move || company.get() == Some(true)>"On for everyone"</option>
                                <option value="off" prop:selected=move || company.get() == Some(false)>"Off for everyone"</option>
                            </select>
                            {move || co.error(path).map(|e| view! { <span class="field-error" role="alert">{e}</span> })}
                        </div>
                    </fieldset>
                </Show>
            </div>
        }
    };
    // Memos, so reading the company again sets a field only when its own value changed.
    let method = Memo::new(move |_| match co.text("signing.method") {
        m if m.is_empty() => "none".to_string(),
        m => m,
    });
    let method = move || method.get();
    let dp = Memo::new(move |_| {
        co.value("sccm.dp_groups")
            .and_then(|v| v.as_array().cloned())
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    });
    let remember = Memo::new(move |_| {
        co.value("intune.remember_sign_in")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    });
    let company_name = move || {
        co.view
            .with_untracked(|v| v.as_ref().map(|v| v.name.clone()))
            .unwrap_or_default()
    };
    view! {
        {company_notes(co)}
        <section class="group">
            <h3>"Deployment tools"</h3>
            <div class="toggles">
                {feature("intune", "Microsoft Intune", "Off hides the .intunewin output, Company Portal fields, tenant settings and publishing.")}
                {feature("sccm", "Configuration Manager (SCCM)", "Off hides site settings, content share, DP groups and publishing.")}
                {feature("workspaceone", "Workspace ONE", "Off hides the zip and detection script for the UEM console.")}
            </div>
            <p class="hint gap-above">"The PSADT package and the detection script are built either way. Workspace ONE adds a zip and a detection script to upload in the UEM console; adtwrap does not connect to Workspace ONE. With all three off, the Publish step is hidden. A tool the company has decided on is on or off for every packager, as company.toml says; the others are each packager's own choice."</p>
        </section>
        <section class="group" data-feature="intune"><h3>"Intune"</h3><div class="grid">
            <Show when=move || co.loaded()>
                <fieldset class="lock" prop:disabled=move || !co.writable()>
                    {company_text_checked(co, "intune.tenant_id", "Tenant ID", true, "The directory ID, or a domain of the tenant.", check_tenant)}
                    {company_text_checked(co, "intune.client_id", "App registration (client ID)", true, "", check_client)}
                </fieldset>
                {app_registration(c)}
                <fieldset class="lock" prop:disabled=move || !co.writable()><div class="field wide">
                    <label class="toggle"><input type="checkbox" aria-label="Remember the Intune sign-in" data-co-path="intune.remember_sign_in"
                        prop:checked=remember
                        on:change=move |ev| {
                            // On is the default and is not written; off is.
                            let on = event_target_checked(&ev);
                            co.save_at("intune.remember_sign_in", patch_at("intune.remember_sign_in", if on { Value::Null } else { Value::Bool(false) }));
                        } />
                        <span>"Remember the Intune sign-in"<small>"Kept in Windows Credential Manager for each packager on this computer. Off keeps it in memory only: everyone signs in again each time adtwrap starts, and a sign-in remembered earlier is removed."</small></span></label>
                </div></fieldset>
            </Show>
        </div>
        <Show when=move || co.loaded()>{move || intune_sign_in(co)}</Show>
        </section>
        <Show when=move || co.loaded() fallback=move || no_company(co)>
            <section class="group" data-feature="sccm"><h3>"Configuration Manager"</h3><fieldset class="lock" prop:disabled=move || !co.writable()><div class="grid">
                {company_text(co, "sccm.site_server", "Site server", true, "")}
                {company_text(co, "sccm.site_code", "Site code", true, "")}
                {company_text(co, "sccm.content_share", "Content source share", true, "")}
                <div class="field"><label>"DP groups"</label>
                    <input type="text" aria-label="DP groups" data-co-path="sccm.dp_groups" prop:value=dp
                        on:change=move |ev| {
                            let groups: Vec<String> = event_target_value(&ev)
                                .split(',')
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                            co.save_at("sccm.dp_groups", json!({ "sccm": { "dp_groups": groups } }));
                        } />
                    {move || co.error("sccm.dp_groups").map(|e| view! { <span class="field-error" role="alert">{e}</span> })}
                    <span class="inherit">"Comma separated."</span></div>
                {company_text(co, "sccm.app_folder", "Console folder", true, "Under Software Library › Applications, such as Vendors\\{vendor}; {vendor} and {name} are the package's. Empty leaves new applications in the root.")}
            </div></fieldset></section>
            <section class="group"><h3>"Review"</h3><fieldset class="lock" prop:disabled=move || !co.writable()><div class="field wide">
                <label class="toggle"><input type="checkbox" aria-label="Require an approval before publishing" data-co-path="require_approval"
                    prop:checked=move || co.value("require_approval").and_then(|v| v.as_bool()).unwrap_or(false)
                    on:change=move |ev| {
                        // Off is the default and is not written.
                        let on = event_target_checked(&ev);
                        co.save_at("require_approval", patch_at("require_approval", if on { Value::Bool(true) } else { Value::Null }));
                    } />
                    <span>"Require an approval before publishing"<small>"Publishing to Intune and Configuration Manager, and making the files to upload to Intune or Workspace ONE by hand, waits until one of the reviewers below, other than the packager who built the package, approves the build in the Publish step. A new build needs a new approval."</small></span></label>
            </div></fieldset>
            {reviewers(co)}</section>
            <section class="group"><h3>"Code signing"</h3><fieldset class="lock" prop:disabled=move || !co.writable()><div class="grid">
                <div class="field"><label for="signing-method">"Method"</label>
                    <select id="signing-method" data-co-path="signing.method" prop:value=method
                        on:change=move |ev| co.save_at("signing.method", json!({ "signing": { "method": event_target_value(&ev) } }))>
                        <option value="none">"Not signed"</option>
                        <option value="thumbprint">"Certificate thumbprint"</option>
                        <option value="pfx">"PFX file"</option>
                        <option value="sign-server">"Keyfactor SignServer"</option>
                        // Not offered; shown only for a company.toml that already names it.
                        <option value="trusted-signing" disabled=true hidden=move || method() != "trusted-signing">"Azure Trusted Signing (not supported yet)"</option>
                    </select>
                    {move || co.error("signing.method").map(|e| view! { <span class="field-error" role="alert">{e}</span> })}
                    <span class="inherit">{move || match method().as_str() {
                        "thumbprint" => "A code signing certificate in CurrentUser\\My or LocalMachine\\My on the computer that builds.",
                        "pfx" => "A PFX file the builder can read; its password is kept below, in Credential Manager.",
                        "sign-server" => "Each script is sent to the company's SignServer, which signs and timestamps it. Every build asks for your user name and password; they are not saved.",
                        "trusted-signing" => "Azure Trusted Signing is not supported yet: a build stops until another method is chosen.",
                        _ => "The scripts are not signed.",
                    }}</span>
                </div>
                <Show when=move || method() == "thumbprint">
                    {company_text(co, "signing.thumbprint", "Thumbprint", true, "")}
                </Show>
                <Show when=move || method() == "pfx">
                    {company_text(co, "signing.pfx_path", "PFX file", true, "")}
                </Show>
                <Show when=move || method() == "sign-server">
                    {company_text(co, "signing.signserver_url", "SignServer address", true, "")}
                    {company_text(co, "signing.signserver_worker", "Worker", true, "")}
                </Show>
                <Show when=move || matches!(method().as_str(), "thumbprint" | "pfx")>
                    {company_text(co, "signing.timestamp_server", "Timestamp server", true, "")}
                </Show>
                <Show when=move || method() == "trusted-signing">
                    {company_text(co, "signing.trusted_signing_account", "Trusted Signing account", true, "")}
                </Show>
            </div></fieldset></section>
            <Show when=move || method() == "pfx">
                {move || pfx_password(company_name(), co)}
            </Show>
            <p class="hint">"Publishing and signing settings belong to the company and are saved in its company.toml."</p>
        </Show>
    }
}

/// What the app registration for Publish to Intune needs, as a checklist.
fn app_registration(c: Ctx) -> impl IntoView {
    view! {
        <div class="field wide">
            <span class="field-label">"The app registration in Entra ID needs"</span>
            <ol class="setup-list">
                <li>"Platform: Mobile and desktop applications."</li>
                <li>"Redirect URI: "<code>"http://localhost"</code>" "
                    <button class="btn small" type="button" aria-label="Copy http://localhost"
                        on:click=move |_| { crate::menu::copy("http://localhost".into()); c.say("Copied http://localhost") }>"Copy"</button></li>
                <li>"API permission: Microsoft Graph, delegated, "<code>"DeviceManagementApps.ReadWrite.All"</code>"."</li>
                <li>"Admin consent granted for that permission."</li>
            </ol>
        </div>
    }
}

/// Who is signed in to Intune for the company, with Sign in and Sign out.
fn intune_sign_in(co: Co) -> impl IntoView {
    let c = co.c;
    let name = co
        .view
        .with_untracked(|v| v.as_ref().map(|v| v.name.clone()))
        .unwrap_or_default();
    let status = RwSignal::new(None::<crate::dto::IntuneSignIn>);
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let name = StoredValue::new(name);
    let load = move || {
        let n = name.get_value();
        spawn_local(async move {
            match api::call::<crate::dto::IntuneSignIn>(
                "intune_company_status",
                json!({ "name": n }),
            )
            .await
            {
                Ok(s) => {
                    status.try_set(Some(s));
                }
                Err(e) => {
                    error.try_set(Some(e));
                }
            }
        });
    };
    load();
    // A changed tenant or app registration asks again.
    Effect::new(move |prev: Option<(String, String)>| {
        let now = (co.text("intune.tenant_id"), co.text("intune.client_id"));
        if prev.is_some_and(|p| p != now) {
            load();
        }
        now
    });
    let sign_in = move |_| {
        let n = name.get_value();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match api::call::<Option<String>>("intune_company_sign_in", json!({ "name": n })).await
            {
                Ok(a) => c.say(format!(
                    "Signed in to Intune as {}",
                    a.unwrap_or_else(|| "(unknown account)".into())
                )),
                Err(e) => {
                    c.log(format!("Intune sign-in: {e}"));
                    error.try_set(Some(e));
                }
            }
            busy.try_set(false);
            load();
        });
    };
    let sign_out = move |_| {
        let n = name.get_value();
        error.set(None);
        spawn_local(async move {
            if let Err(e) = api::run("intune_company_sign_out", json!({ "name": n })).await {
                error.try_set(Some(e));
            }
            load();
        });
    };
    let cancel = move |_| {
        spawn_local(async move {
            let _ = api::run("intune_cancel", json!({ "what": "sign_in" })).await;
        });
    };
    view! {
        <div class="field mt-12">
            <span class="field-label">"Sign-in"</span>
            {move || match status.get() {
                None => view! { <span class="hint">"Reading…"</span> }.into_any(),
                Some(s) => match (s.problem, s.account) {
                    (Some(_), _) => view! { <span class="hint">"Set the tenant and the app registration above to sign in."</span> }.into_any(),
                    (None, Some(a)) => view! {
                        <span>{format!("Signed in as {a}")}" "
                            <button class="btn small" type="button" prop:disabled=busy on:click=sign_out>"Sign out"</button></span>
                    }.into_any(),
                    (None, None) => view! {
                        <span>"Not signed in. "
                            <button class="btn small" type="button" prop:disabled=busy on:click=sign_in>
                                {move || if busy.get() { "Waiting for the browser…" } else { "Sign in" }}</button>
                            {move || busy.get().then(|| view! { " " <button class="btn small" type="button" on:click=cancel>"Cancel"</button> })}</span>
                    }.into_any(),
                },
            }}
            {move || error.get().map(|e| view! { <span class="field-error" role="alert">{e}</span> })}
        </div>
    }
}

/// The PFX password goes straight to Windows Credential Manager; it is never shown again.
fn pfx_password(company: String, co: Co) -> impl IntoView {
    let c = co.c;
    let pw = RwSignal::new(String::new());
    let pw_error = RwSignal::new(None::<String>);
    let company = StoredValue::new(company);
    let store = move |password: Option<String>| {
        let name = company.get_value();
        spawn_local(async move {
            let clearing = password.is_none();
            match api::run(
                "pfx_password",
                json!({ "name": name, "password": password }),
            )
            .await
            {
                Ok(()) => {
                    pw.set(String::new());
                    pw_error.set(None);
                    co.view.update(|l| {
                        if let Some(l) = l {
                            l.pfx_password_set = !clearing
                        }
                    });
                    c.say(if clearing {
                        "PFX password removed"
                    } else {
                        "PFX password stored in Credential Manager"
                    });
                }
                Err(e) => {
                    c.log(format!("PFX password: {e}"));
                    pw_error.try_set(Some(e));
                }
            }
        });
    };
    let set = move || {
        co.view
            .with(|l| l.as_ref().is_some_and(|l| l.pfx_password_set))
    };
    view! {
        <section class="group"><h3>"PFX password"</h3>
            <p class="hint gap-below">{move || if set() {
                "A password is stored in Windows Credential Manager for this company."
            } else {
                "No password is stored yet. It is kept in Windows Credential Manager, never in company.toml."
            }}</p>
            <div style="display:flex;gap:8px;flex-wrap:wrap">
                <input type="password" aria-label="PFX password" autocomplete="off" style="flex:1;min-width:200px"
                    prop:value=pw on:input=move |ev| pw.set(event_target_value(&ev)) />
                <button class="btn small" type="button" prop:disabled=move || pw.get().is_empty()
                    on:click=move |_| store(Some(pw.get_untracked()))>"Store"</button>
                <button class="btn small danger" type="button" prop:disabled=move || !set()
                    title=move || if set() { "Delete the stored password from Credential Manager" } else { "No password is stored" }
                    on:click=move |_| c.confirm_danger(
                        "Remove the PFX password",
                        "The password is deleted from Windows Credential Manager on this computer. Builds that sign with the PFX stop until it is stored again.",
                        "Remove password",
                        move || store(None),
                    )>"Remove password"</button>
            </div>
            {move || pw_error.get().map(|e| view! { <span class="field-error" role="alert">{e}</span> })}
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::why_read_only;

    #[test]
    fn a_link_is_not_called_missing_access() {
        let link = why_read_only(r"D:\Labb", true);
        assert!(link.starts_with(r"D:\Labb\.adtwrap is a link") && !link.contains("access"));
        let access = why_read_only(r"D:\Labb", false);
        assert!(access.contains(r"write access to D:\Labb\.adtwrap") && !access.contains("link"));
    }
}
