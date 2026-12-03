//! The start view: the active company's packages as Vendor → App → Version, and the
//! selected version's folders, handover note and lock.

use std::collections::{BTreeMap, HashSet};

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;
use wasm_bindgen::JsCast;

use crate::api;
use crate::dto::{Entry, IndexRead, PackageView};
use crate::menu::{self, Item};
use crate::state::{Ctx, Modal, Step, ctx, days_ago};
use crate::widgets::app_icon;

/// Rows rendered at most while searching, so a broad query stays quick.
const MAX_ROWS: usize = 400;

const RESCAN_TIP: &str = "Reads every package again; slow on a share with many packages. The list is otherwise kept up to date from the index, and checked against the folders when the window comes back.";

/// Lower-cased vendor → (vendor, lower-cased app → (app, versions)).
type Groups = BTreeMap<String, (String, BTreeMap<String, (String, Vec<Entry>)>)>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Filter {
    NotBuilt,
    /// Never tested, or the last test did not pass.
    NotTested,
    Warn,
    Recent,
    Mine,
}

#[component]
pub fn StartView() -> impl IntoView {
    let c = ctx();
    let has_company = move || {
        c.info.with(|i| {
            i.as_ref()
                .is_some_and(|i| i.settings.active_company.is_some())
        })
    };
    view! {
        <Show when=has_company fallback=Welcome>
            <div class="view start">
                <Tree />
                <Detail />
            </div>
        </Show>
    }
}

#[component]
fn Welcome() -> impl IntoView {
    let c = ctx();
    view! {
        <div class="empty-state welcome">
            <div>
                {move || c.error.get().map(|e| view! { <p class="err-text">{e}</p> })}
                <h2>"Welcome to adtwrap"</h2>
                <p>"A team keeps its companies in one shared folder, such as \\\\server\\Packaging. Each company folder brings its settings and templates, so finding the folder is all it takes to start."</p>
                <div class="row-actions">
                    <button class="btn primary" type="button" on:click=move |_| c.modal.set(Modal::FindCompanies { folder: None })>"Find companies in a folder…"</button>
                    <button class="btn" type="button" on:click=move |_| c.modal.set(Modal::CreateCompany)>"Create a new company…"</button>
                </div>
            </div>
        </div>
    }
}

#[component]
fn Tree() -> impl IntoView {
    let c = ctx();
    let q = RwSignal::new(String::new());
    let filters = RwSignal::new(HashSet::<Filter>::new());
    let expanded = RwSignal::new(HashSet::<String>::new());
    let user = move || {
        c.info
            .with(|i| i.as_ref().map(|i| i.user.clone()).unwrap_or_default())
    };

    let matches = move |e: &Entry, q: &str, f: &HashSet<Filter>, user: &str, since: &str| {
        let text = q.is_empty()
            || q.split_whitespace().all(|w| {
                e.vendor.to_lowercase().contains(w)
                    || e.app.to_lowercase().contains(w)
                    || e.version.to_lowercase().contains(w)
            });
        text && f.iter().all(|f| match f {
            Filter::NotBuilt => e.status == "none",
            Filter::NotTested => e.tested.as_deref() != Some("passed"),
            Filter::Warn => e.status == "warn",
            Filter::Recent => e.changed.as_deref().is_some_and(|d| d >= since),
            Filter::Mine => e
                .packager
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case(user)),
        })
    };

    // vendor → app → versions, after search and filters.
    let groups = Memo::new(move |_| {
        let query = q.get().to_lowercase();
        let f = filters.get();
        let me = user();
        let since = days_ago(7);
        let mut out: Groups = BTreeMap::new();
        c.index.with(|i| {
            for e in i.iter().flat_map(|i| i.entries.iter()) {
                if !matches(e, query.trim(), &f, &me, &since) {
                    continue;
                }
                let v = out
                    .entry(e.vendor.to_lowercase())
                    .or_insert_with(|| (e.vendor.clone(), BTreeMap::new()));
                v.1.entry(e.app.to_lowercase())
                    .or_insert_with(|| (e.app.clone(), Vec::new()))
                    .1
                    .push(e.clone());
            }
        });
        out
    });
    let searching = move || !q.get().trim().is_empty() || !filters.get().is_empty();

    let count = move || {
        c.index.with(|i| {
            i.as_ref().map_or(String::new(), |i| {
                let shown: usize = groups.with(|g| g.values().map(|(_, a)| a.len()).sum());
                let apps = if searching() { shown } else { i.apps };
                format!(
                    "{apps} app{} · {} version{}",
                    if apps == 1 { "" } else { "s" },
                    i.entries.len(),
                    if i.entries.len() == 1 { "" } else { "s" }
                )
            })
        })
    };
    let index_note = move || {
        c.index.with(|i| {
            i.as_ref().map(|i| {
                let shown = c.index_read.get();
                if c.index_loading.get() {
                    match (c.index_reading.get(), shown) {
                        (IndexRead::Full, _) => "Reading every package again…".to_string(),
                        (_, IndexRead::Index) => format!(
                            "Index loaded in {} ms · checking the folders for packages added or removed…",
                            i.ms
                        ),
                        _ => "Checking the folders for packages added or removed…".to_string(),
                    }
                } else {
                    match shown {
                        IndexRead::Index => format!("Read from the index in {} ms", i.ms),
                        IndexRead::Check => format!(
                            "From the index, checked against the folders in {} ms",
                            i.ms
                        ),
                        IndexRead::Full => format!("Read every package in {} ms", i.ms),
                    }
                }
            })
        })
    };

    let chip = move |f: Filter, label: &'static str| {
        view! {
            <button type="button" class="fchip" aria-pressed=move || filters.with(|s| s.contains(&f)).to_string()
                on:click=move |_| filters.update(|s| { if !s.remove(&f) { s.insert(f); } })>{label}</button>
        }
    };

    // The row that is in the Tab order (roving focus), by its `data-tree-key`.
    let tab_key = StoredValue::new(None::<String>);
    let tree = NodeRef::<leptos::html::Ul>::new();
    let tabindex = move |key: &str| {
        if tab_key.with_value(|k| k.as_deref() == Some(key)) {
            "0"
        } else {
            "-1"
        }
    };
    let rows = move || {
        let open_all = searching();
        // Once the rows are on screen, one of them takes Tab.
        request_animation_frame(move || {
            if let Some(Some(ul)) = tree.try_get_untracked() {
                ensure_tab_stop(&ul);
            }
        });
        let mut budget = MAX_ROWS;
        let mut items = Vec::new();
        for (vk, (vendor, apps)) in groups.get() {
            if budget == 0 {
                break;
            }
            budget -= 1;
            let vopen = open_all || expanded.with(|e| e.contains(&vk));
            let napps = apps.len();
            let vk2 = vk.clone();
            let vk3 = vk.clone();
            let app_keys: Vec<String> = apps.keys().map(|ak| format!("{vk}/{ak}")).collect();
            let first = apps
                .values()
                .next()
                .and_then(|(_, v)| v.first())
                .map(|e| (e.vendor.clone(), e.app.clone(), e.version.clone()));
            let vendor_name = vendor.clone();
            let children = vopen.then(|| {
                let mut kids = Vec::new();
                for (ak, (app, versions)) in apps {
                    if budget == 0 {
                        break;
                    }
                    budget -= 1;
                    let key = format!("{vk}/{ak}");
                    let aopen = open_all || expanded.with(|e| e.contains(&key));
                    let key2 = key.clone();
                    let mut vs = versions.clone();
                    vs.sort_by(|a, b| natural(&b.version, &a.version));
                    let n = vs.len();
                    let latest = vs.first().map(|e| (e.vendor.clone(), e.app.clone(), e.version.clone()));
                    let key3 = key.clone();
                    let app_key = format!("a\u{1f}{key}");
                    let leaves = aopen.then(|| {
                        vs.into_iter().map(|e| {
                            let id = (e.vendor.clone(), e.app.clone(), e.version.clone());
                            // The selection marks the row in place: picking another version does not
                            // rebuild the tree.
                            let is_sel = {
                                let id = StoredValue::new(id.clone());
                                move || c.selected.with(|s| id.with_value(|id| s.as_ref() == Some(id)))
                            };
                            let id2 = id.clone();
                            let id3 = id.clone();
                            let row_key = version_key(&id);
                            let dot = match e.status.as_str() { "built" => "dot ok", "warn" => "dot warn", _ => "dot" };
                            let built = match e.status.as_str() {
                                "warn" => format!("Built with warnings {}", e.built.clone().unwrap_or_default()),
                                _ => e.built.clone().map(|b| format!("Built {b}")).unwrap_or_else(|| "Not built".into()),
                            };
                            // The name of the mark says how the last test went as well: the
                            // mark beside it is a word for the eye, with the rest in a tooltip.
                            let built = match tested(&e) {
                                Some((_, _, long)) => format!("{built}. {long}"),
                                None => built,
                            };
                            let title = e.built.clone().map(|b| format!("built {b}")).unwrap_or_else(|| "not built".into());
                            view! {
                                <li role="none"><div class:sel=is_sel role="treeitem" prop:ariaLevel="3" aria-selected=move || is_sel().to_string()
                                    tabindex=tabindex(&row_key) data-tree-key=row_key
                                    on:click=move |_| c.selected.set(Some(id.clone()))
                                    on:dblclick=move |_| open_version(c, id3.clone())
                                    on:contextmenu=move |ev| {
                                        menu::claim(&ev);
                                        c.selected.set(Some(id2.clone()));
                                        let pos = menu::at(&ev);
                                        let id = id2.clone();
                                        spawn_local(async move {
                                            if let Some(p) = package(c, id).await { menu::show_at(c, pos, version_menu(c, p)) }
                                        });
                                    }>
                                    <span class="tw"></span><span class="ver">{e.version.clone()}</span>
                                    {marks(&e)}
                                    <span class="vs" title=title>{crate::widgets::state_mark(dot, built)}</span>
                                </div></li>
                            }
                        }).collect_view()
                    });
                    kids.push(view! {
                        <li role="none">
                            <div role="treeitem" prop:ariaLevel="2" aria-expanded=aopen.to_string()
                                tabindex=tabindex(&app_key) data-tree-key=app_key
                                on:click=move |_| expanded.update(|s| { if !s.remove(&key2) { s.insert(key2.clone()); } })
                                on:contextmenu=move |ev| {
                                    menu::claim(&ev);
                                    let pos = menu::at(&ev);
                                    let (Some(id), key) = (latest.clone(), key3.clone()) else { return };
                                    spawn_local(async move {
                                        if let Some(p) = package(c, id).await { menu::show_at(c, pos, app_menu(c, p, expanded, key, aopen)) }
                                    });
                                }>
                                <span class="tw">{if aopen { "▾" } else { "▸" }}</span>{app}<span class="n">{n}</span>
                            </div>
                            {leaves.map(|l| view! { <ul role="group">{l}</ul> })}
                        </li>
                    });
                }
                kids.collect_view()
            });
            let vendor_key = format!("v\u{1f}{vk}");
            items.push(view! {
                <li role="none">
                    <div role="treeitem" prop:ariaLevel="1" aria-expanded=vopen.to_string()
                        tabindex=tabindex(&vendor_key) data-tree-key=vendor_key
                        on:click=move |_| expanded.update(|s| { if !s.remove(&vk2) { s.insert(vk2.clone()); } })
                        on:contextmenu=move |ev| {
                            menu::claim(&ev);
                            let pos = menu::at(&ev);
                            let Some(id) = first.clone() else { return };
                            let (name, vk, keys) = (vendor_name.clone(), vk3.clone(), app_keys.clone());
                            spawn_local(async move {
                                if let Some(p) = package(c, id).await { menu::show_at(c, pos, vendor_menu(c, p, name, expanded, vk, keys)) }
                            });
                        }>
                        <span class="tw">{if vopen { "▾" } else { "▸" }}</span><b>{vendor}</b><span class="n">{napps}</span>
                    </div>
                    {children.map(|ch| view! { <ul role="group">{ch}</ul> })}
                </li>
            });
        }
        if items.is_empty() {
            // The company folder is not reachable (a share that is away): why, and a way to
            // look again, instead of an empty tree.
            if let Some(e) = c.index_error.get() {
                return view! {
                    <li class="empty" role="alert">
                        <p class="err-text gap-below">{e}</p>
                        <button class="btn small" type="button" prop:disabled=move || c.index_loading.get()
                            on:click=move |_| c.load_index(false)>
                            {move || if c.index_loading.get() { "Trying…" } else { "Try again" }}</button>
                    </li>
                }
                .into_any();
            }
            let msg = if c.index.with(Option::is_none) && c.index_loading.get() {
                "Reading packages…"
            } else if c
                .index
                .with(|i| i.as_ref().is_some_and(|i| i.entries.is_empty()))
            {
                "No packages yet. Drop an installer on the window or use New package."
            } else {
                "Nothing matches."
            };
            return view! { <li class="empty">{msg}</li> }.into_any();
        }
        let capped = budget == 0;
        view! {
            {items.collect_view()}
            {capped.then(|| view! { <li class="empty">"Showing the first matches; narrow the search for more."</li> })}
        }
        .into_any()
    };

    view! {
        <aside class="tree" on:contextmenu=move |ev| {
            let editable = ev.target()
                .and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok())
                .is_some_and(|el| menu::editable(&el));
            if editable { return }
            let root = c.index.with_untracked(|i| i.as_ref().map(|i| i.root.clone()));
            menu::show(&ev, vec![
                Item::new("New package…", move || c.modal.set(Modal::NewPackage { installer: None, vendor: None })),
                Item::new("Rescan", move || c.load_index(true)),
                match root {
                    Some(r) => Item::new("Open company folder", explorer(c, r)),
                    None => Item::off("Open company folder"),
                },
            ]);
        }>
            <h3>"Packages"</h3>
            <div class="root">{move || c.index.with(|i| i.as_ref().map(|i| i.root.clone()))}</div>
            <div class="tree-tools">
                <input type="search" placeholder="Search vendor, app or version" aria-label="Search packages" title="Search packages (Ctrl+O); Down goes to the list"
                    prop:value=q on:input=move |ev| q.set(event_target_value(&ev))
                    on:keydown=move |ev| {
                        if (ev.key() == "ArrowDown" || ev.key() == "Enter")
                            && let Some(ul) = tree.get_untracked()
                        {
                            ev.prevent_default();
                            ensure_tab_stop(&ul);
                            if let Some(row) = ul.query_selector("[role=treeitem][tabindex='0']").ok().flatten() {
                                let _ = row.unchecked_into::<web_sys::HtmlElement>().focus();
                            }
                        }
                    } />
                <div class="filters" role="group" aria-label="Filters">
                    {chip(Filter::NotBuilt, "Not built")}
                    {chip(Filter::NotTested, "Test not passed")}
                    {chip(Filter::Warn, "Has warnings")}
                    {chip(Filter::Recent, "Changed 7 days")}
                    {chip(Filter::Mine, "Mine")}
                </div>
                <div class="tree-count"><span>{count}</span>
                    <button type="button" class="btn small" title=RESCAN_TIP
                        prop:disabled=move || c.index_loading.get() && c.index_reading.get() == IndexRead::Full
                        on:click=move |_| c.load_index(true)>"Rescan"</button></div>
                <div class="tree-index">{index_note}</div>
            </div>
            <ul role="tree" aria-label="Packages" node_ref=tree
                on:focusin=move |ev| {
                    // The row in focus is the one Tab comes back to.
                    if let Some(el) = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                        && let Some(key) = el.get_attribute("data-tree-key")
                    {
                        if let Some(ul) = tree.get_untracked() {
                            for other in menu::all_under(&ul, "[role=treeitem][tabindex='0']") {
                                let _ = other.set_attribute("tabindex", "-1");
                            }
                        }
                        let _ = el.set_attribute("tabindex", "0");
                        tab_key.set_value(Some(key));
                    }
                }
                on:keydown=move |ev| tree_keys(c, &ev)>{rows}</ul>
        </aside>
    }
}

/// The `data-tree-key` of a version row.
fn version_key((vendor, app, version): &(String, String, String)) -> String {
    format!("p\u{1f}{vendor}\u{1f}{app}\u{1f}{version}")
}

/// The version a `data-tree-key` names, for a version row.
fn version_of(key: &str) -> Option<(String, String, String)> {
    let mut parts = key.strip_prefix("p\u{1f}")?.split('\u{1f}');
    Some((
        parts.next()?.to_string(),
        parts.next()?.to_string(),
        parts.next()?.to_string(),
    ))
}

/// Opens a version from the tree for editing.
fn open_version(c: Ctx, id: (String, String, String)) {
    c.selected.set(Some(id.clone()));
    spawn_local(async move {
        if let Some(p) = package(c, id).await {
            c.open_package(p.project_dir, "normal");
        }
    });
}

/// Gives Tab to the selected version, else the first row, when no row has it (after the
/// rows were rebuilt, or the one that had it was folded away).
fn ensure_tab_stop(ul: &web_sys::Element) {
    if ul
        .query_selector("[role=treeitem][tabindex='0']")
        .ok()
        .flatten()
        .is_some()
    {
        return;
    }
    let pick = ul
        .query_selector("[role=treeitem][aria-selected=true]")
        .ok()
        .flatten()
        .or_else(|| ul.query_selector("[role=treeitem]").ok().flatten());
    if let Some(el) = pick {
        let _ = el.set_attribute("tabindex", "0");
    }
}

/// The keys of the package tree: Up and Down move between rows, Right opens a vendor or
/// app (or goes into it), Left closes it (or goes up to it), Enter opens a version or folds
/// a row, Space selects a version or folds a row.
fn tree_keys(c: Ctx, ev: &leptos::ev::KeyboardEvent) {
    let Some(ul) = ev
        .current_target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
    else {
        return;
    };
    let Some(row) = ev
        .target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        .and_then(|el| el.closest("[role=treeitem]").ok().flatten())
    else {
        return;
    };
    let key = row.get_attribute("data-tree-key").unwrap_or_default();
    let expanded = row.get_attribute("aria-expanded");
    let focus = |el: Option<web_sys::Element>| {
        if let Some(el) = el {
            let _ = el.unchecked_into::<web_sys::HtmlElement>().focus();
        }
    };
    // A fold or a selection rebuilds the rows: the same row takes focus again after.
    let press_and_refocus = |row: &web_sys::Element| {
        row.unchecked_ref::<web_sys::HtmlElement>().click();
        let (ul, key) = (ul.clone(), key.clone());
        request_animation_frame(move || {
            let again = menu::all_under(&ul, "[role=treeitem]")
                .into_iter()
                .find(|r| r.get_attribute("data-tree-key").as_deref() == Some(key.as_str()));
            if let Some(el) = again {
                let _ = el.unchecked_into::<web_sys::HtmlElement>().focus();
            }
        });
    };
    let rows = menu::all_under(&ul, "[role=treeitem]");
    match ev.key().as_str() {
        k @ ("ArrowDown" | "ArrowUp" | "Home" | "End") => {
            ev.prevent_default();
            focus(menu::arrow_target(&rows, &row, k, true, false));
        }
        "ArrowRight" => {
            ev.prevent_default();
            match expanded.as_deref() {
                Some("false") => press_and_refocus(&row),
                Some("true") => focus(menu::arrow_target(&rows, &row, "ArrowDown", true, false)),
                _ => {}
            }
        }
        "ArrowLeft" => {
            ev.prevent_default();
            if expanded.as_deref() == Some("true") {
                press_and_refocus(&row);
            } else {
                // Up to the row this one is inside.
                let parent = row
                    .parent_element()
                    .and_then(|li| li.parent_element())
                    .filter(|g| g.get_attribute("role").as_deref() == Some("group"))
                    .and_then(|g| g.parent_element())
                    .and_then(|li| li.query_selector(":scope > [role=treeitem]").ok().flatten());
                focus(parent);
            }
        }
        "Enter" => {
            ev.prevent_default();
            match version_of(&key) {
                Some(id) => open_version(c, id),
                None => press_and_refocus(&row),
            }
        }
        " " => {
            ev.prevent_default();
            press_and_refocus(&row);
        }
        _ => {}
    }
}

/// How the last test went, as (class, short text, long text).
fn tested(e: &Entry) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match e.tested.as_deref()? {
        "passed" => ("ok", "tested", "The last test passed"),
        "left_behind" => ("warn", "left behind", "The last test left something behind"),
        _ => ("err", "test failed", "The last test failed"),
    })
}

/// The marks after a version in the tree: tested and published.
fn marks(e: &Entry) -> impl IntoView + use<> {
    let test = tested(e).map(|(class, short, long)| {
        view! { <span class=format!("vmark {class}") title=long>{short}</span> }
    });
    let published = e.published.clone().map(|when| {
        view! { <span class="vmark pub" title=format!("Published {when}")>"published"</span> }
    });
    view! { {test}{published} }
}

/// The package view of one version, for a menu; a failure is said.
async fn package(c: Ctx, (vendor, app, version): (String, String, String)) -> Option<PackageView> {
    match api::call::<PackageView>(
        "package",
        json!({ "vendor": vendor, "app": app, "version": version }),
    )
    .await
    {
        Ok(p) => Some(p),
        Err(e) => {
            c.fail(e);
            None
        }
    }
}

/// The folder holding `path`.
fn parent(path: &str) -> String {
    path.rsplit_once('\\').map_or(path, |(p, _)| p).to_string()
}

fn explorer(c: Ctx, path: String) -> impl Fn() + Send + Sync + 'static {
    move || {
        let p = path.clone();
        spawn_local(async move {
            if let Err(e) = api::run("show_in_explorer", json!({ "path": p })).await {
                c.fail(e)
            }
        });
    }
}

fn version_menu(c: Ctx, p: PackageView) -> Vec<Item> {
    let pd = p.project_dir.clone();
    let locked = p.lock.is_some() && !p.lock_is_mine;
    let has = |f: &str| p.documentation.iter().any(|d| d.eq_ignore_ascii_case(f));
    let doc = |f: &str| format!("{}\\{f}", p.documentation_dir);
    let name = format!("{} {} {}", p.entry.vendor, p.entry.app, p.entry.version);
    let dir = p.dir.clone();
    vec![
        Item::new("Open package", {
            let d = pd.clone();
            move || c.open_package(d.clone(), "normal")
        }),
        Item::new("Open read-only", {
            let d = pd.clone();
            move || c.open_package(d.clone(), "readonly")
        }),
        Item::new("New version from this…", {
            let (d, v) = (pd.clone(), p.entry.version.clone());
            move || {
                c.modal.set(Modal::NewVersion {
                    project_dir: d.clone(),
                    from: v.clone(),
                })
            }
        }),
        Item::Line,
        Item::when(!locked, "Build", {
            let d = pd.clone();
            move || c.open_package_then(d.clone(), "normal", Some(Step::Build), |c| c.build())
        }),
        // Tests the release there is; a package never built is built first.
        Item::when(!locked, "Run test in Windows Sandbox", {
            let d = pd.clone();
            let built = !p.release.is_empty();
            move || {
                c.open_package_then(d.clone(), "normal", Some(Step::Test), move |c| {
                    if built {
                        c.test(true)
                    } else {
                        c.build_and_test()
                    }
                })
            }
        }),
        Item::Line,
        Item::sub(
            "Show in Explorer",
            vec![
                Item::new("Package folder", explorer(c, p.dir.clone())),
                Item::new("Project", explorer(c, pd.clone())),
                Item::when(
                    !p.release.is_empty(),
                    "Release",
                    explorer(c, format!("{}\\Release", p.dir)),
                ),
                Item::new("Documentation", explorer(c, p.documentation_dir.clone())),
            ],
        ),
        Item::when(has("NOTES.md"), "Open NOTES.md", {
            let f = doc("NOTES.md");
            move || c.modal.set(Modal::Doc(f.clone()))
        }),
        Item::when(has("PACKAGING-REPORT.md"), "Open packaging report", {
            let f = doc("PACKAGING-REPORT.md");
            move || c.modal.set(Modal::Doc(f.clone()))
        }),
        Item::Line,
        Item::new("Copy path", move || menu::copy(dir.clone())),
        Item::new("Copy name", move || menu::copy(name.clone())),
    ]
}

/// `p` is the app's latest version.
fn app_menu(
    c: Ctx,
    p: PackageView,
    expanded: RwSignal<HashSet<String>>,
    key: String,
    open: bool,
) -> Vec<Item> {
    vec![
        Item::new(
            format!("New version of {} {}…", p.entry.app, p.entry.version),
            {
                let (d, v) = (p.project_dir.clone(), p.entry.version.clone());
                move || {
                    c.modal.set(Modal::NewVersion {
                        project_dir: d.clone(),
                        from: v.clone(),
                    })
                }
            },
        ),
        Item::new("Show in Explorer", explorer(c, parent(&p.dir))),
        Item::Line,
        Item::new(if open { "Collapse" } else { "Expand" }, move || {
            expanded.update(|s| {
                if !s.remove(&key) {
                    s.insert(key.clone());
                }
            })
        }),
    ]
}

/// `p` is any version of the vendor's, for its folder.
fn vendor_menu(
    c: Ctx,
    p: PackageView,
    vendor: String,
    expanded: RwSignal<HashSet<String>>,
    vk: String,
    app_keys: Vec<String>,
) -> Vec<Item> {
    let (vk2, keys2) = (vk.clone(), app_keys.clone());
    vec![
        Item::new(format!("New package for {vendor}…"), move || {
            c.modal.set(Modal::NewPackage {
                installer: None,
                vendor: Some(vendor.clone()),
            })
        }),
        Item::new("Show in Explorer", explorer(c, parent(&parent(&p.dir)))),
        Item::Line,
        Item::new("Expand all", move || {
            expanded.update(|s| {
                s.insert(vk.clone());
                s.extend(app_keys.iter().cloned());
            })
        }),
        Item::new("Collapse all", move || {
            expanded.update(|s| {
                s.remove(&vk2);
                for k in &keys2 {
                    s.remove(k);
                }
            })
        }),
    ]
}

/// Compares versions number by number, so 10.2 sorts after 9.14.
pub(crate) fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |s: &str| -> Vec<(u64, String)> {
        s.split(['.', '-', '_'])
            .map(|p| (p.parse().unwrap_or(0), p.to_string()))
            .collect()
    };
    parts(a).cmp(&parts(b))
}

#[component]
fn Detail() -> impl IntoView {
    let c = ctx();
    let detail = RwSignal::new(None::<PackageView>);
    // Read when a version is picked, and again when the window comes back (its lock and
    // state may have changed elsewhere).
    let reads = StoredValue::new(0u64);
    Effect::new(move |was: Option<Option<(String, String, String)>>| {
        c.refreshed.track();
        let selected = c.selected.get();
        // Read again for the same version: a failure leaves what is shown.
        let again = was.as_ref() == Some(&selected);
        if let Some(id) = selected.clone() {
            let (vendor, app, version) = id.clone();
            let n = reads.get_value() + 1;
            reads.set_value(n);
            spawn_local(async move {
                let r = api::call::<PackageView>(
                    "package",
                    json!({ "vendor": vendor, "app": app, "version": version }),
                )
                .await;
                // Another version was picked meanwhile, or read again: the newer answer
                // is the one to show.
                if c.selected.try_get_untracked().flatten().as_ref() != Some(&id)
                    || reads.try_get_value() != Some(n)
                {
                    return;
                }
                match r {
                    Ok(p) => {
                        if detail.with_untracked(|d| d.as_ref() != Some(&p)) {
                            detail.try_set(Some(p));
                        }
                    }
                    Err(_) if again => {}
                    Err(e) => {
                        detail.try_set(None);
                        c.fail(e);
                    }
                }
            });
        } else {
            detail.set(None);
        }
        selected
    });

    move || {
        match detail.get() {
        None => view! {
            <div class="detail empty-state"><div><p>"Select a version to see its folders and handover notes."</p></div></div>
        }
        .into_any(),
        Some(p) => {
            let title = format!("{} {}", p.entry.app, p.entry.version);
            let status = match p.entry.status.as_str() {
                "built" => view! { <span class="badge ok">{format!("Built {}", p.entry.built.clone().unwrap_or_default())}</span> }.into_any(),
                "warn" => view! { <span class="badge warn">{format!("Built with {} warning(s)", p.entry.warnings)}</span> }.into_any(),
                _ => view! { <span class="badge">"Not built"</span> }.into_any(),
            };
            let pd = p.project_dir.clone();
            let pd2 = p.project_dir.clone();
            let pd3 = p.project_dir.clone();
            let dir = p.dir.clone();
            let from = p.entry.version.clone();
            let stale = p.lock_is_stale;
            let lock = p.lock.clone().filter(|_| !p.lock_is_mine).map(|l| {
                let (ro, take) = (pd2.clone(), pd3.clone());
                let holder = Some(l.clone());
                if stale {
                    // Not refreshed for long: left open, and Open package above takes it.
                    return view! {
                        <div class="locked">
                            <span class="badge">"Left open"</span>
                            <p>{format!("Left open by {} on {} since {}; opening it takes it over.", l.user, l.machine, l.since_short())}</p>
                            <button class="btn small" type="button" on:click=move |_| c.open_package(ro.clone(), "readonly")>"Open read-only"</button>
                        </div>
                    }
                    .into_any();
                }
                view! {
                    <div class="locked">
                        <span class="badge warn">"Open elsewhere"</span>
                        <p>{format!("{} has this version open on {} since {}.", l.user, l.machine, l.since_short())}</p>
                        <button class="btn small" type="button" on:click=move |_| c.open_package(ro.clone(), "readonly")>"Open read-only"</button>
                        <button class="btn small" type="button" on:click=move |_| crate::shell::take_over(c, take.clone(), holder.clone())>"Take over lock"</button>
                    </div>
                }
                .into_any()
            });
            let handover = p.handover.clone().map(|h| view! {
                <div class="handover"><h4>"Handover from the last packager"</h4><p style="white-space:pre-wrap">{h}</p></div>
            });
            let docs_dir = p.documentation_dir.clone();
            let docs = p.documentation.iter().map(|d| {
                let path = format!("{docs_dir}\\{d}");
                let name = d.clone();
                if d.ends_with('\\') {
                    view! { <li>{name}</li> }.into_any()
                } else {
                    view! { <li><button type="button" class="linkbtn" on:click=move |_| c.modal.set(Modal::Doc(path.clone()))>{name}</button></li> }.into_any()
                }
            }).collect_view();
            let project = p.project.iter().map(|f| view! { <li>{f.clone()}</li> }).collect_view();
            let release = if p.release.is_empty() {
                view! { <li>"(not built yet)"</li> }.into_any()
            } else {
                p.release.iter().map(|f| {
                    let feature = [("Intune\\", "intune"), ("SCCM\\", "sccm"), ("WorkspaceONE\\", "workspaceone")]
                        .into_iter()
                        .find_map(|(dir, key)| f.starts_with(dir).then_some(key));
                    view! { <li data-feature=feature>{f.clone()}</li> }
                }).collect_view().into_any()
            };
            view! {
                <div class="detail">
                    <div class="panel-head" style="align-items:center">
                        {app_icon(p.icon.clone(), p.entry.app.clone(), "md")}
                        <h2>{title}</h2>{status}
                        {p.revision.clone().map(|r| view! { <span class="badge">{format!("rev {r}")}</span> })}
                        {match tested(&p.entry) {
                            Some((class, _, long)) => view! { <span class=format!("badge {class}")>{long}</span> }.into_any(),
                            None => view! { <span class="badge">"Not tested"</span> }.into_any(),
                        }}
                        {p.entry.published.clone().map(|w| view! { <span class="badge ok">{format!("Published {w}")}</span> })}
                    </div>
                    <p class="lede mono" style="color:var(--muted);margin:6px 0 0;overflow-wrap:anywhere">{p.dir.clone()}</p>
                    <div style="display:flex;gap:8px;margin-top:14px;flex-wrap:wrap">
                        <button class="btn primary" type="button" on:click=move |_| c.open_package(pd.clone(), "normal")>"Open package"</button>
                        <button class="btn" type="button" on:click=move |_| c.modal.set(Modal::NewVersion { project_dir: pd3.clone(), from: from.clone() })>"New version from this…"</button>
                        <button class="btn" type="button" on:click=move |_| {
                            let d = dir.clone();
                            spawn_local(async move { if let Err(e) = api::run("show_in_explorer", json!({ "path": d })).await { c.fail(e) } });
                        }>"Show in Explorer"</button>
                    </div>
                    {lock}
                    {handover}
                    <div class="folders">
                        <div class="folder"><h4>"Documentation\\"</h4><ul>{docs}</ul></div>
                        <div class="folder"><h4>"Project\\"</h4><ul>{project}</ul></div>
                        <div class="folder"><h4>"Release\\"</h4><ul>{release}</ul></div>
                    </div>
                    {(!p.versions.is_empty()).then(|| view! { <p class="hint" style="margin-top:14px">{format!("Other versions: {}", p.versions.join(", "))}</p> })}
                </div>
            }
            .into_any()
        }
    }
    }
}
