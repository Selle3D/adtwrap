//! The start view: the active company's packages as Vendor → App → Version, and the
//! selected version's folders, handover note and lock.

use std::collections::{BTreeMap, HashSet};

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use crate::api;
use crate::dto::{Entry, PackageView};
use crate::state::{Modal, ctx, days_ago};
use crate::widgets::app_icon;

/// Rows rendered at most while searching, so a broad query stays quick.
const MAX_ROWS: usize = 400;

/// Lower-cased vendor → (vendor, lower-cased app → (app, versions)).
type Groups = BTreeMap<String, (String, BTreeMap<String, (String, Vec<Entry>)>)>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Filter {
    NotBuilt,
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
                <p>"Packages live in a company folder: Vendor\\App\\Version\\{Documentation, Project, Release}. Add the first company to start."</p>
                <button class="btn primary" type="button" on:click=move |_| c.modal.set(Modal::Company(None))>"+ Add company…"</button>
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
                if c.index_loading.get() {
                    format!("Index loaded in {} ms · checking against disk…", i.ms)
                } else {
                    format!(
                        "Read in {} ms{}",
                        i.ms,
                        if i.cached {
                            " from the index"
                        } else {
                            " from the folders"
                        }
                    )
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

    let rows = move || {
        let open_all = searching();
        let sel = c.selected.get();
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
                    let leaves = aopen.then(|| {
                        vs.into_iter().map(|e| {
                            let id = (e.vendor.clone(), e.app.clone(), e.version.clone());
                            let is_sel = sel.as_ref() == Some(&id);
                            let dot = match e.status.as_str() { "built" => "dot ok", "warn" => "dot warn", _ => "dot" };
                            let title = e.built.clone().map(|b| format!("built {b}")).unwrap_or_else(|| "not built".into());
                            view! {
                                <li><div class:sel=is_sel on:click=move |_| c.selected.set(Some(id.clone()))>
                                    <span class="tw"></span><span class="ver">{e.version.clone()}</span>
                                    <span class="vs" title=title><span class=dot></span></span>
                                </div></li>
                            }
                        }).collect_view()
                    });
                    kids.push(view! {
                        <li>
                            <div on:click=move |_| expanded.update(|s| { if !s.remove(&key2) { s.insert(key2.clone()); } })>
                                <span class="tw">{if aopen { "▾" } else { "▸" }}</span>{app}<span class="n">{n}</span>
                            </div>
                            {leaves.map(|l| view! { <ul>{l}</ul> })}
                        </li>
                    });
                }
                kids.collect_view()
            });
            items.push(view! {
                <li>
                    <div on:click=move |_| expanded.update(|s| { if !s.remove(&vk2) { s.insert(vk2.clone()); } })>
                        <span class="tw">{if vopen { "▾" } else { "▸" }}</span><b>{vendor}</b><span class="n">{napps}</span>
                    </div>
                    {children.map(|ch| view! { <ul>{ch}</ul> })}
                </li>
            });
        }
        if items.is_empty() {
            let msg = if c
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
        <aside class="tree">
            <h3>"Packages"</h3>
            <div class="root">{move || c.index.with(|i| i.as_ref().map(|i| i.root.clone()))}</div>
            <div class="tree-tools">
                <input type="search" placeholder="Search vendor, app or version" aria-label="Search packages"
                    prop:value=q on:input=move |ev| q.set(event_target_value(&ev)) />
                <div class="filters" role="group" aria-label="Filters">
                    {chip(Filter::NotBuilt, "Not built")}
                    {chip(Filter::Warn, "Has warnings")}
                    {chip(Filter::Recent, "Changed 7 days")}
                    {chip(Filter::Mine, "Mine")}
                </div>
                <div class="tree-count"><span>{count}</span>
                    <button type="button" class="btn ghost small" on:click=move |_| c.load_index(true)>"Rescan"</button></div>
                <div class="tree-index">{index_note}</div>
            </div>
            <ul>{rows}</ul>
        </aside>
    }
}

/// Compares versions number by number, so 10.2 sorts after 9.14.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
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
    Effect::new(move |_| {
        if let Some((vendor, app, version)) = c.selected.get() {
            spawn_local(async move {
                match api::call::<PackageView>(
                    "package",
                    json!({ "vendor": vendor, "app": app, "version": version }),
                )
                .await
                {
                    Ok(p) => detail.set(Some(p)),
                    Err(e) => {
                        detail.set(None);
                        c.say(e);
                    }
                }
            });
        } else {
            detail.set(None);
        }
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
            let lock = p.lock.clone().filter(|_| !p.lock_is_mine).map(|l| {
                let (ro, take) = (pd2.clone(), pd3.clone());
                view! {
                    <div class="locked">
                        <span class="badge warn">"Open elsewhere"</span>
                        <p>{format!("{} has this version open on {} since {}.", l.user, l.machine, l.since)}</p>
                        <button class="btn small" type="button" on:click=move |_| c.open_package(ro.clone(), "readonly")>"Open read-only"</button>
                        <button class="btn small" type="button" on:click=move |_| c.open_package(take.clone(), "takeover")>"Take over lock"</button>
                    </div>
                }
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
                    let intune = f.starts_with("Intune\\");
                    view! { <li data-feature=intune.then_some("intune")>{f.clone()}</li> }
                }).collect_view().into_any()
            };
            view! {
                <div class="detail">
                    <div class="panel-head" style="align-items:center">
                        {app_icon(p.icon.clone(), p.entry.app.clone(), "md")}
                        <h2>{title}</h2>{status}
                        {p.revision.clone().map(|r| view! { <span class="badge">{format!("rev {r}")}</span> })}
                    </div>
                    <p class="lede mono" style="color:var(--muted);margin:6px 0 0">{p.dir.clone()}</p>
                    <div style="display:flex;gap:8px;margin-top:14px;flex-wrap:wrap">
                        <button class="btn primary" type="button" on:click=move |_| c.open_package(pd.clone(), "normal")>"Open package"</button>
                        <button class="btn" type="button" on:click=move |_| c.modal.set(Modal::NewVersion { project_dir: pd3.clone(), from: from.clone() })>"New version from this…"</button>
                        <button class="btn" type="button" on:click=move |_| {
                            let d = dir.clone();
                            spawn_local(async move { if let Err(e) = api::run("show_in_explorer", json!({ "path": d })).await { c.say(e) } });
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
