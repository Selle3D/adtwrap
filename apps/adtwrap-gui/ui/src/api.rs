//! Calls into the Tauri backend and listens for its events.

use serde::Serialize;
use serde::de::DeserializeOwned;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = invoke, catch)]
    async fn tauri_invoke(cmd: &str, args: JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "event"], js_name = listen)]
    async fn tauri_listen(event: &str, handler: &Closure<dyn FnMut(JsValue)>) -> JsValue;
}

/// Calls backend command `cmd` with `args` (a struct or `serde_json::json!` object whose
/// keys are the command's parameter names).
pub async fn call<R: DeserializeOwned>(cmd: &str, args: impl Serialize) -> Result<R, String> {
    let args = args
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(|e| e.to_string())?;
    // The backend's own messages are for people; what goes wrong between the two sides is
    // said in words, with the command name kept for the developer console.
    match tauri_invoke(cmd, args).await {
        Ok(v) => serde_wasm_bindgen::from_value(v).map_err(|e| {
            console_error(&format!("{cmd}: unexpected answer: {e}"));
            "adtwrap could not read the answer to a request; the developer console has the details."
                .to_string()
        }),
        Err(e) => Err(e.as_string().unwrap_or_else(|| {
            console_error(&format!("{cmd} failed: {e:?}"));
            "A request to adtwrap failed; the developer console has the details.".to_string()
        })),
    }
}

fn console_error(text: &str) {
    web_sys::console::error_1(&JsValue::from_str(text));
}

/// Like [`call`] for commands that return nothing.
pub async fn run(cmd: &str, args: impl Serialize) -> Result<(), String> {
    call::<serde_json::Value>(cmd, args).await.map(|_| ())
}

/// Listens for `event` for the lifetime of the window.
pub fn listen<T: DeserializeOwned + 'static>(event: &'static str, mut f: impl FnMut(T) + 'static) {
    let handler = Closure::<dyn FnMut(JsValue)>::new(move |e: JsValue| {
        let payload = js_sys::Reflect::get(&e, &JsValue::from_str("payload")).unwrap_or(e);
        if let Ok(v) = serde_wasm_bindgen::from_value::<T>(payload) {
            f(v);
        }
    });
    wasm_bindgen_futures::spawn_local(async move {
        tauri_listen(event, &handler).await;
        handler.forget();
    });
}

/// No arguments.
#[derive(Serialize)]
pub struct None {}
