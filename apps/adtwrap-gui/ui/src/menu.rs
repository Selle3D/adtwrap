//! The window's own right-click menu, in place of WebView2's: that one offers Back, Reload
//! (which throws away unsaved changes), Save as and Print. Text fields and the script editor
//! keep the browser's menu for cut, copy and paste.

use std::sync::Arc;

use leptos::ev;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, MouseEvent};

use crate::state::{Ctx, Modal, Step, View, ctx};

type Action = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub enum Item {
    Do {
        label: String,
        action: Option<Action>,
    },
    Sub {
        label: String,
        items: Vec<Item>,
    },
    Line,
}

impl Item {
    pub fn new(label: impl Into<String>, action: impl Fn() + Send + Sync + 'static) -> Self {
        Self::Do {
            label: label.into(),
            action: Some(Arc::new(action)),
        }
    }

    /// Shown, but not available here.
    pub fn off(label: impl Into<String>) -> Self {
        Self::Do {
            label: label.into(),
            action: None,
        }
    }

    pub fn when(
        on: bool,
        label: impl Into<String>,
        action: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        if on {
            Self::new(label, action)
        } else {
            Self::off(label)
        }
    }

    pub fn sub(label: impl Into<String>, items: Vec<Item>) -> Self {
        Self::Sub {
            label: label.into(),
            items,
        }
    }
}

#[derive(Clone)]
pub struct Menu {
    x: f64,
    y: f64,
    items: Vec<Item>,
}

/// Where a right-click happened, for a menu shown once something has been fetched (with
/// [`show_at`], which takes the `Ctx`: after an `.await` there is no context to look up).
pub fn at(ev: &MouseEvent) -> (f64, f64) {
    (f64::from(ev.client_x()), f64::from(ev.client_y()))
}

/// Shows `items` where `ev` happened, instead of the browser's menu and any menu of an
/// element around it.
pub fn show(ev: &MouseEvent, items: Vec<Item>) {
    claim(ev);
    show_at(ctx(), at(ev), items);
}

/// Takes a right-click for this element: no browser menu, no menu of an element around it.
pub fn claim(ev: &MouseEvent) {
    ev.prevent_default();
    ev.stop_propagation();
}

pub fn show_at(c: Ctx, (x, y): (f64, f64), items: Vec<Item>) {
    c.menu.set(Some(Menu { x, y, items }));
}

pub fn copy(text: String) {
    if let Some(w) = web_sys::window() {
        let _ = w.navigator().clipboard().write_text(&text);
    }
}

fn close() {
    ctx().menu.set(None);
}

/// Text fields, lists and the script editor keep the browser's menu.
pub fn editable(el: &Element) -> bool {
    el.closest(
        "input, textarea, select, [contenteditable='true'], [contenteditable=''], .monaco-editor",
    )
    .ok()
    .flatten()
    .is_some()
}

#[component]
pub fn ContextMenu() -> impl IntoView {
    let c = ctx();
    // Elements with a menu of their own claim the click; everywhere else the browser's menu
    // is replaced, by Copy for a log, by nothing otherwise.
    // The menu lives as long as the window, so the listeners are never removed.
    let _ = window_event_listener(ev::contextmenu, move |e| {
        if e.default_prevented() {
            return;
        }
        let Some(el) = e.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
            return;
        };
        if editable(&el) {
            c.menu.set(None);
            return;
        }
        e.prevent_default();
        match el.closest(".log").ok().flatten() {
            Some(log) => {
                let line = el
                    .closest(".log > *")
                    .ok()
                    .flatten()
                    .and_then(|l| l.text_content());
                let all = log
                    .dyn_into::<HtmlElement>()
                    .map(|l| l.inner_text())
                    .unwrap_or_default();
                show_at(
                    c,
                    at(&e),
                    vec![
                        match line {
                            Some(l) => Item::new("Copy line", move || copy(l.clone())),
                            None => Item::off("Copy line"),
                        },
                        Item::new("Copy log", move || copy(all.clone())),
                    ],
                );
            }
            None => c.menu.set(None),
        }
    });
    // Reload and Print would leave the window or lose unsaved changes.
    let _ = window_event_listener(ev::keydown, move |e| {
        let key = e.key();
        let ctrl = e.ctrl_key() || e.meta_key();
        if key == "F5" || (ctrl && matches!(key.as_str(), "r" | "R" | "p" | "P")) {
            e.prevent_default();
        }
        // Ctrl+S saves what is waiting, in a field too; WebView2 would offer to save the
        // page as a file instead. Not while a dialog is open: its fields are not saved yet.
        if ctrl && !e.alt_key() && matches!(key.as_str(), "s" | "S") {
            e.prevent_default();
            if c.modal.with_untracked(|m| *m == Modal::None) {
                c.save_all();
            }
            return;
        }
        if key == "Escape" && c.menu.with_untracked(Option::is_some) {
            e.prevent_default();
            c.menu.set(None);
        } else if key == "Escape" && c.activity_open.get_untracked() {
            e.prevent_default();
            c.activity_open.set(false);
        } else if key == "Escape"
            && !e.default_prevented()
            && c.modal.with_untracked(|m| *m != Modal::None)
        {
            // Focus left the dialog (a click on its backdrop text): it still closes.
            e.prevent_default();
            c.modal.set(Modal::None);
        }
        if ctrl && !e.alt_key() && !e.default_prevented() {
            let in_field = e
                .target()
                .and_then(|t| t.dyn_into::<Element>().ok())
                .is_some_and(|el| editable(&el));
            if shortcut(c, &key, e.shift_key(), in_field) {
                e.prevent_default();
            }
        }
    });
    move || c.menu.get().map(|m| view! { <MenuList menu=m /> })
}

/// The window's Ctrl shortcuts; whether `key` was one. Undo and redo in a text field, a list
/// or the script editor stay the field's own.
fn shortcut(c: Ctx, key: &str, shift: bool, in_field: bool) -> bool {
    // A dialog or a menu takes the keys while it is open.
    if c.modal.with_untracked(|m| *m != Modal::None) || c.menu.with_untracked(Option::is_some) {
        return false;
    }
    let open = c.project_dir().is_some();
    let steps = |c: Ctx, s: Step| {
        c.view.set(View::Editor);
        c.step.set(s);
    };
    match key.to_ascii_lowercase().as_str() {
        "z" if !in_field && open => {
            if shift {
                c.redo()
            } else {
                c.undo()
            }
        }
        "y" if !in_field && open => c.redo(),
        "z" | "y" => return false,
        "n" => c.new_package(),
        "o" => {
            c.view.set(View::Start);
            // After the start view is on screen.
            set_timeout(
                || {
                    if let Some(el) = web_sys::window()
                        .and_then(|w| w.document())
                        .and_then(|d| d.query_selector(".tree input[type=search]").ok().flatten())
                    {
                        let el = el.unchecked_into::<web_sys::HtmlInputElement>();
                        let _ = el.focus();
                        el.select();
                    }
                },
                std::time::Duration::from_millis(30),
            );
        }
        "b" if open => {
            c.view.set(View::Editor);
            if shift { c.build_and_test() } else { c.build() }
        }
        "t" if open => {
            c.view.set(View::Editor);
            c.test(false)
        }
        "pageup" | "pagedown" if open => {
            let at = c.step.get_untracked().number() - 1;
            let n = Step::ALL.len();
            let next = if key.eq_ignore_ascii_case("pagedown") {
                (at + 1) % n
            } else {
                (at + n - 1) % n
            };
            steps(c, Step::ALL[next]);
        }
        k if open && k.len() == 1 && ("1"..="9").contains(&k) => {
            let i = k.parse::<usize>().unwrap_or(1) - 1;
            steps(c, Step::ALL[i]);
        }
        _ => return false,
    }
    true
}

#[component]
fn MenuList(menu: Menu) -> impl IntoView {
    let list = NodeRef::<leptos::html::Ul>::new();
    let (w, h) = web_sys::window()
        .map(|w| {
            let n = |v: Result<wasm_bindgen::JsValue, _>| {
                v.ok().and_then(|v| v.as_f64()).unwrap_or(1000.0)
            };
            (n(w.inner_width()), n(w.inner_height()))
        })
        .unwrap_or((1000.0, 800.0));
    // Kept inside the window; a submenu opens to the left when there is no room on the right.
    let rows = menu.items.len() as f64;
    let left = menu.x.min(w - 250.0).max(4.0);
    let top = menu.y.min(h - rows * 30.0 - 12.0).max(4.0);
    let flip = left > w - 500.0;
    list.on_load(move |ul| {
        // The guess above does not know the menu's real size (long labels, separators):
        // measured now, it is moved back inside the window if it still sticks out.
        let r = ul.get_bounding_client_rect();
        if r.right() > w - 4.0 || r.bottom() > h - 4.0 {
            let x = r.left().min(w - r.width() - 4.0).max(4.0);
            let y = r.top().min(h - r.height() - 4.0).max(4.0);
            let _ = ul.set_attribute("style", &format!("left:{x}px;top:{y}px"));
        }
        if let Some(first) = ul.query_selector("button:not([disabled])").ok().flatten() {
            let _ = first.unchecked_into::<HtmlElement>().focus();
        }
    });
    view! {
        <div class="menu-shade" on:mousedown=|_| close() on:wheel=|_| close()
            on:contextmenu=|e| { e.prevent_default(); close() }></div>
        <ul class="ctxmenu" class:flip=flip role="menu" node_ref=list on:keydown=keys
            style=format!("left:{left}px;top:{top}px")>
            {render(menu.items)}
        </ul>
    }
}

fn render(items: Vec<Item>) -> AnyView {
    items
        .into_iter()
        .map(|item| match item {
            Item::Do { label, action } => {
                let off = action.is_none();
                view! {
                    <li role="none"><button type="button" role="menuitem" disabled=off
                        on:click=move |_| { close(); if let Some(a) = &action { a() } }>{label}</button></li>
                }
                .into_any()
            }
            Item::Sub { label, items } => view! {
                <li role="none" class="has-sub">
                    <button type="button" role="menuitem" aria-haspopup="menu">{label}<span class="arrow">"▸"</span></button>
                    <ul class="ctxmenu sub" role="menu">{render(items)}</ul>
                </li>
            }
            .into_any(),
            Item::Line => view! { <li role="separator" class="sep"></li> }.into_any(),
        })
        .collect_view()
        .into_any()
}

/// Where an arrow key moves focus among `items` from `current`: Down and Up for a
/// `vertical` list, Right and Left for a row, Home and End to the ends. `wrap` goes round
/// from the last to the first. None for any other key.
pub fn arrow_target(
    items: &[Element],
    current: &Element,
    key: &str,
    vertical: bool,
    wrap: bool,
) -> Option<Element> {
    let n = items.len();
    if n == 0 {
        return None;
    }
    let (next, prev) = if vertical {
        ("ArrowDown", "ArrowUp")
    } else {
        ("ArrowRight", "ArrowLeft")
    };
    let at = items.iter().position(|b| b == current);
    let to = match key {
        "Home" => 0,
        "End" => n - 1,
        k if k == next => match at {
            None => 0,
            Some(i) if i + 1 < n => i + 1,
            Some(_) if wrap => 0,
            Some(i) => i,
        },
        k if k == prev => match at {
            None => n - 1,
            Some(0) if wrap => n - 1,
            Some(0) => 0,
            Some(i) => i - 1,
        },
        _ => return None,
    };
    items.get(to).cloned()
}

/// The elements matching `selector` under `root`, in document order.
pub fn all_under(root: &Element, selector: &str) -> Vec<Element> {
    root.query_selector_all(selector)
        .map(|l| {
            (0..l.length())
                .filter_map(|i| l.item(i)?.dyn_into().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Arrow keys in a tab list (`role=tablist` on `list`): move to the next tab and show it, as
/// a click on it does. Both directions work, since the step rail turns into a row in a
/// narrow window. Only the selected tab is in the Tab order (`tabindex`).
/// `e` comes from the tab list's own `on:keydown`.
pub fn tab_keys(e: &ev::KeyboardEvent) {
    let Some(list) = e
        .current_target()
        .and_then(|t| t.dyn_into::<Element>().ok())
    else {
        return;
    };
    let list = &list;
    let Some(active) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.active_element())
    else {
        return;
    };
    let tabs: Vec<Element> = all_under(list, "[role=tab]")
        .into_iter()
        .filter(|t| {
            t.dyn_ref::<HtmlElement>()
                .is_some_and(|h| h.offset_parent().is_some())
        })
        .collect();
    let key = e.key();
    let to = arrow_target(&tabs, &active, &key, true, true)
        .or_else(|| arrow_target(&tabs, &active, &key, false, true));
    if let Some(t) = to {
        e.prevent_default();
        let t = t.unchecked_into::<HtmlElement>();
        t.click();
        let _ = t.focus();
    }
}

/// Arrow keys move through the items of the list in focus, Right and Left into and out of
/// a submenu; Enter and Space are the buttons' own.
fn keys(e: ev::KeyboardEvent) {
    let Some(active) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.active_element())
    else {
        return;
    };
    let Some(li) = active.parent_element() else {
        return;
    };
    let Some(ul) = li.parent_element() else {
        return;
    };
    let focus = |el: Option<Element>| {
        if let Some(el) = el {
            let _ = el.unchecked_into::<HtmlElement>().focus();
        }
    };
    let buttons = |ul: &Element| -> Vec<Element> {
        let list = ul
            .query_selector_all(":scope > li > button:not([disabled])")
            .ok();
        list.map(|l| {
            (0..l.length())
                .filter_map(|i| l.item(i)?.dyn_into().ok())
                .collect()
        })
        .unwrap_or_default()
    };
    match e.key().as_str() {
        "ArrowDown" | "ArrowUp" => {
            e.prevent_default();
            focus(arrow_target(&buttons(&ul), &active, &e.key(), true, true));
        }
        "ArrowRight" => {
            if let Some(sub) = li.query_selector(":scope > ul").ok().flatten() {
                e.prevent_default();
                focus(buttons(&sub).first().cloned());
            }
        }
        "ArrowLeft" if ul.class_list().contains("sub") => {
            e.prevent_default();
            focus(
                ul.parent_element()
                    .and_then(|p| p.query_selector(":scope > button").ok().flatten()),
            );
        }
        _ => {}
    }
}
