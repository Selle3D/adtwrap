//! The PowerShell editor: the vendored Monaco, with completion from the PSADT catalog.
//! `vendor/editor-bridge.js` does the Monaco side.

use leptos::html::Div;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = adtEditor, js_name = create)]
    async fn ed_create(
        el: web_sys::HtmlElement,
        value: &str,
        read_only: bool,
        on_change: &Closure<dyn FnMut(String)>,
    ) -> JsValue;
    #[wasm_bindgen(js_namespace = adtEditor, js_name = setValue)]
    fn ed_set_value(id: f64, value: &str);
    #[wasm_bindgen(js_namespace = adtEditor, js_name = setReadOnly)]
    fn ed_set_read_only(id: f64, read_only: bool);
    #[wasm_bindgen(js_namespace = adtEditor, js_name = dispose)]
    fn ed_dispose(id: f64);
    #[wasm_bindgen(js_namespace = adtEditor, js_name = setFiles)]
    fn ed_set_files(files: JsValue);
    #[wasm_bindgen(js_namespace = adtEditor, js_name = setTheme)]
    fn ed_set_theme();
}

/// The window's theme was applied: the editors take its colours.
pub fn refresh_theme() {
    ed_set_theme();
}

/// The package's file names, offered when a parameter wants a file.
pub fn set_files(files: &[String]) {
    if let Ok(v) = serde_wasm_bindgen::to_value(files) {
        ed_set_files(v);
    }
}

#[component]
pub fn CodeEditor(
    #[prop(into)] value: Signal<String>,
    #[prop(into)] read_only: Signal<bool>,
    on_change: impl Fn(String) + 'static,
    #[prop(default = "220px")] height: &'static str,
) -> impl IntoView {
    let host = NodeRef::<Div>::new();
    let id = StoredValue::new_local(None::<f64>);
    let on_change = StoredValue::new_local(Some(on_change));

    Effect::new(move |_| {
        let Some(el) = host.get() else { return };
        if id.get_value().is_some() {
            return;
        }
        let Some(f) = on_change.try_update_value(Option::take).flatten() else {
            return;
        };
        let cb = Closure::<dyn FnMut(String)>::new(f);
        let initial = value.get_untracked();
        let ro = read_only.get_untracked();
        leptos::task::spawn_local(async move {
            let el: web_sys::HtmlElement = el.into();
            if let Some(n) = ed_create(el, &initial, ro, &cb).await.as_f64() {
                id.set_value(Some(n));
            }
            // Monaco calls it for as long as the editor lives; the editor is disposed with
            // the component, after which it is never called again.
            cb.forget();
        });
    });
    Effect::new(move |_| {
        let v = value.get();
        if let Some(n) = id.get_value() {
            ed_set_value(n, &v);
        }
    });
    Effect::new(move |_| {
        let ro = read_only.get();
        if let Some(n) = id.get_value() {
            ed_set_read_only(n, ro);
        }
    });
    on_cleanup(move || {
        if let Some(n) = id.try_get_value().flatten() {
            ed_dispose(n);
        }
    });

    view! { <div class="code-host" node_ref=host style=format!("height:{height}")></div> }
}
