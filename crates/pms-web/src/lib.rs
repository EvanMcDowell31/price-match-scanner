//! The Price Match Scanner app: Leptos with client-side rendering, compiled to
//! wasm.
//!
//! Browser-only code sits behind `cfg(target_arch = "wasm32")`, so the crate
//! also compiles natively and its pure parts run under `cargo test`.
//!
//! For now this is the build's hello app (task T03): a heading, and a button
//! that sends a message through the decoder's worker and shows the echo. The
//! app shell replaces it (T30).

use leptos::prelude::*;

/// The app's name, shown as the page's heading.
pub const APP_NAME: &str = "Price Match Scanner";

/// The decoder's worker script, next to `index.html`.
pub const DECODER_WORKER: &str = "./decoder-worker.js";

/// The service worker's script; its scope is its own folder, `./`.
pub const SERVICE_WORKER: &str = "./sw.js";

/// What the button sends through the worker.
pub const PING: &str = "ping";

/// The text shown once the worker has echoed a message.
pub fn worker_reply(echo: &str) -> String {
    format!("The decoder worker replied: {echo}")
}

/// The root component.
#[component]
pub fn App() -> impl IntoView {
    let (reply, set_reply) = signal(String::new());
    view! {
        <main>
            <h1>{APP_NAME}</h1>
            <button type="button" on:click=move |_| ping_decoder(set_reply)>
                "Check the decoder"
            </button>
            <p id="decoder-reply" aria-live="polite">{move || reply.get()}</p>
        </main>
    }
}

/// Starts a decoder worker, sends it [`PING`] and shows its echo.
#[cfg(target_arch = "wasm32")]
fn ping_decoder(set_reply: WriteSignal<String>) {
    if let Err(err) = browser::ping_decoder(set_reply) {
        web_sys::console::error_1(&err);
        set_reply.set("The decoder worker did not start.".to_owned());
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn ping_decoder(set_reply: WriteSignal<String>) {
    set_reply.set("The decoder runs only in a browser.".to_owned());
}

/// Entry point: wasm-bindgen runs it once the module is initialised.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
    browser::register_service_worker();
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use leptos::prelude::*;
    use wasm_bindgen::{JsCast, JsValue, closure::Closure};
    use wasm_bindgen_futures::{JsFuture, spawn_local};
    use web_sys::{MessageEvent, Worker, WorkerOptions, WorkerType};

    /// What the worker posts once it listens (`pms_decoder::READY`).
    const WORKER_READY: &str = "ready";

    /// A module worker that, once ready, gets [`super::PING`]; its echo is
    /// shown and the worker ends.
    pub fn ping_decoder(set_reply: WriteSignal<String>) -> Result<(), JsValue> {
        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let worker = Worker::new_with_options(super::DECODER_WORKER, &options)?;
        let port = worker.clone();
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            match event.data().as_string() {
                Some(ready) if ready == WORKER_READY => {
                    if let Err(err) = port.post_message(&JsValue::from_str(super::PING)) {
                        web_sys::console::error_1(&err);
                    }
                }
                Some(echo) => {
                    set_reply.set(super::worker_reply(&echo));
                    port.terminate();
                }
                None => {}
            }
        });
        worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        // The handler lives as long as the worker.
        on_message.forget();
        Ok(())
    }

    /// Registers `sw.js`, which caches the app shell for offline use.
    pub fn register_service_worker() {
        let Some(window) = web_sys::window() else {
            return;
        };
        let navigator = window.navigator();
        // Only secure contexts (https, localhost) have navigator.serviceWorker.
        if !js_sys::Reflect::has(&navigator, &JsValue::from_str("serviceWorker")).unwrap_or(false) {
            return;
        }
        let registration = navigator.service_worker().register(super::SERVICE_WORKER);
        spawn_local(async move {
            if let Err(err) = JsFuture::from(registration).await {
                web_sys::console::error_2(
                    &JsValue::from_str("service worker registration failed:"),
                    &err,
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn app_name() {
        assert_eq!(super::APP_NAME, "Price Match Scanner");
    }

    #[test]
    fn worker_reply_names_the_echo() {
        assert_eq!(
            super::worker_reply(super::PING),
            "The decoder worker replied: ping"
        );
    }
}
