//! The service worker and the network state (docs/PLAN.md 2.5, 1.6).
//!
//! - Registers `./sw.js`, whose scope is its own folder.
//! - When a new worker has installed while another controls the page, sets
//!   [`AppState::update_ready`], and the app shows "Update ready" with a
//!   Reload button. [`apply_update`] (that button) posts
//!   `{type: "SKIP_WAITING"}` to the waiting worker and reloads once it
//!   controls the page. Nothing reloads unasked, so nothing reloads in the
//!   middle of a checkout.
//! - Keeps [`AppState::online`] in step with `navigator.onLine` and the
//!   `online` and `offline` events.

use crate::state::AppState;

/// The service worker's script, next to `index.html`; its scope is `./`.
pub const SERVICE_WORKER: &str = "./sw.js";

/// The message `sw.js` answers with `skipWaiting()`.
pub const SKIP_WAITING: &str = "SKIP_WAITING";

/// Watches the network state and registers the service worker. Call once,
/// at start-up.
pub fn start(state: AppState) {
    #[cfg(target_arch = "wasm32")]
    browser::start(state);
    #[cfg(not(target_arch = "wasm32"))]
    let _ = state;
}

/// Activates the waiting version and reloads into it: the "Update ready"
/// banner's Reload button, and nothing else, calls this.
pub fn apply_update() {
    #[cfg(target_arch = "wasm32")]
    browser::apply_update();
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use std::cell::RefCell;

    use leptos::prelude::*;
    use wasm_bindgen::{JsCast, JsValue, closure::Closure};
    use wasm_bindgen_futures::{JsFuture, spawn_local};
    use web_sys::{
        AddEventListenerOptions, Event, EventTarget, ServiceWorker, ServiceWorkerContainer,
        ServiceWorkerRegistration, ServiceWorkerState,
    };

    use crate::error::reload;
    use crate::state::AppState;

    thread_local! {
        /// The registration, once `register` resolves.
        static REGISTRATION: RefCell<Option<ServiceWorkerRegistration>> = const { RefCell::new(None) };
    }

    pub fn start(state: AppState) {
        let Some(window) = web_sys::window() else {
            return;
        };
        state.online.set(window.navigator().on_line());
        listen(&window, "online", move |_| state.online.set(true));
        listen(&window, "offline", move |_| state.online.set(false));
        if let Some(workers) = service_workers() {
            register(workers, state);
        }
    }

    /// `navigator.serviceWorker`, which only secure contexts (https,
    /// localhost) have.
    fn service_workers() -> Option<ServiceWorkerContainer> {
        let navigator = web_sys::window()?.navigator();
        js_sys::Reflect::has(&navigator, &JsValue::from_str("serviceWorker"))
            .unwrap_or(false)
            .then(|| navigator.service_worker())
    }

    fn register(workers: ServiceWorkerContainer, state: AppState) {
        let registering = workers.register(super::SERVICE_WORKER);
        spawn_local(async move {
            match JsFuture::from(registering).await {
                Ok(registration) => watch(&workers, registration.unchecked_into(), state),
                Err(err) => web_sys::console::error_2(
                    &JsValue::from_str("service worker registration failed:"),
                    &err,
                ),
            }
        });
    }

    /// Sets `update_ready` for a worker that installed before this page
    /// loaded and still waits, and for each one that installs from now on,
    /// while an older one controls the page. The first install of all has
    /// no older one and needs no reload.
    fn watch(
        workers: &ServiceWorkerContainer,
        registration: ServiceWorkerRegistration,
        state: AppState,
    ) {
        if registration.waiting().is_some() && workers.controller().is_some() {
            state.update_ready.set(true);
        }
        // The browser also checks for a new version as the page loads, so
        // one may be installing already.
        if let Some(installing) = registration.installing() {
            watch_install(installing, state);
        }
        let found = registration.clone();
        listen(&registration, "updatefound", move |_| {
            if let Some(installing) = found.installing() {
                watch_install(installing, state);
            }
        });
        REGISTRATION.with(|saved| *saved.borrow_mut() = Some(registration));
    }

    /// Sets `update_ready` once `worker` has installed, if an older worker
    /// controls the page.
    fn watch_install(worker: ServiceWorker, state: AppState) {
        let installed = worker.clone();
        listen(&worker, "statechange", move |_| {
            let controlled = service_workers()
                .and_then(|workers| workers.controller())
                .is_some();
            if installed.state() == ServiceWorkerState::Installed && controlled {
                state.update_ready.set(true);
            }
        });
    }

    pub fn apply_update() {
        let waiting = REGISTRATION.with(|saved| {
            saved
                .borrow()
                .as_ref()
                .and_then(ServiceWorkerRegistration::waiting)
        });
        let (Some(waiting), Some(workers)) = (waiting, service_workers()) else {
            // Nothing waits: another tab may have activated it already.
            reload();
            return;
        };
        // Listening only now, after the tap: the first install's
        // clients.claim() also fires controllerchange, and must not reload.
        let options = AddEventListenerOptions::new();
        options.set_once(true);
        let reload_once = Closure::<dyn FnMut(Event)>::new(|_: Event| reload());
        if let Err(err) = workers.add_event_listener_with_callback_and_add_event_listener_options(
            "controllerchange",
            reload_once.as_ref().unchecked_ref(),
            &options,
        ) {
            web_sys::console::error_1(&err);
            reload();
            return;
        }
        reload_once.forget();
        let message = js_sys::Object::new();
        let posted = js_sys::Reflect::set(&message, &"type".into(), &super::SKIP_WAITING.into())
            .and_then(|_| waiting.post_message(&message));
        if let Err(err) = posted {
            web_sys::console::error_1(&err);
            reload();
        }
    }

    /// Adds `handler` for `event` on `target`, for the page's lifetime.
    fn listen(target: &EventTarget, event: &str, handler: impl FnMut(Event) + 'static) {
        let handler = Closure::<dyn FnMut(Event)>::new(handler);
        if let Err(err) =
            target.add_event_listener_with_callback(event, handler.as_ref().unchecked_ref())
        {
            web_sys::console::error_1(&err);
        }
        handler.forget();
    }
}
