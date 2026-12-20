//! The barcode decoder: rxing behind a Web Worker entry point.
//!
//! Built as an rlib for native benches and as a cdylib for the worker. Until
//! the decoder itself lands (task T25) the worker only echoes, so the build
//! and the e2e smoke test exercise the worker path: `decoder-worker.js` loads
//! this module and calls `start()`.

use wasm_bindgen::prelude::wasm_bindgen;

/// The message the worker posts once `start()` has set its message handler.
/// A message posted to the worker before this one may be lost.
pub const READY: &str = "ready";

/// The decoder's version, so the page can tell which build its worker runs.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

/// The worker's entry point: sets a handler that answers every message with
/// the same data, then posts [`READY`].
///
/// # Errors
///
/// Outside a dedicated worker, or when posting [`READY`] fails.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn start() -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::{JsCast, JsValue, closure::Closure};
    use web_sys::{DedicatedWorkerGlobalScope, MessageEvent};

    console_error_panic_hook::set_once();
    let scope: DedicatedWorkerGlobalScope = js_sys::global()
        .dyn_into()
        .map_err(|_| JsValue::from_str("start() runs only in a dedicated worker"))?;
    let reply_to = scope.clone();
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        if let Err(err) = reply_to.post_message(&event.data()) {
            web_sys::console::error_1(&err);
        }
    });
    scope.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    // The handler lives as long as the worker.
    on_message.forget();
    scope.post_message(&JsValue::from_str(READY))
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_the_crate_version() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
    }
}
