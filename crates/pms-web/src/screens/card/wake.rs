//! The screen wake lock: while the card is open the screen stays on, where
//! the browser has `navigator.wakeLock`, so the card doesn't dim at the
//! register. Nothing is said when the browser lacks it or refuses.
//!
//! web-sys gates the wake lock behind `web_sys_unstable_apis`, so the few
//! calls are declared by hand (CLAUDE.md). The browser drops the lock when
//! the page is hidden; it is asked for again when the page comes back.

/// Keeps the screen on until [`release`].
#[cfg(not(target_arch = "wasm32"))]
pub fn hold() {}

/// Lets the screen sleep again.
#[cfg(not(target_arch = "wasm32"))]
pub fn release() {}

#[cfg(target_arch = "wasm32")]
pub use browser::{hold, release};

#[cfg(target_arch = "wasm32")]
mod browser {
    use std::cell::{Cell, RefCell};

    use leptos::prelude::{document, window, window_event_listener_untyped};
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::wasm_bindgen;
    use wasm_bindgen_futures::{JsFuture, spawn_local};

    #[wasm_bindgen]
    extern "C" {
        /// `navigator.wakeLock`.
        type WakeLockApi;

        #[wasm_bindgen(method)]
        fn request(this: &WakeLockApi, kind: &str) -> js_sys::Promise;

        /// What `request` gives: the lock itself.
        type Sentinel;

        #[wasm_bindgen(method)]
        fn release(this: &Sentinel) -> js_sys::Promise;
    }

    thread_local! {
        /// The lock the browser gave us.
        static HELD: RefCell<Option<Sentinel>> = const { RefCell::new(None) };
        /// The card is open and wants the lock.
        static WANTED: Cell<bool> = const { Cell::new(false) };
        /// The page's visibility listener is installed (once, for good).
        static LISTENING: Cell<bool> = const { Cell::new(false) };
    }

    fn api() -> Option<WakeLockApi> {
        let found = js_sys::Reflect::get(&window().navigator(), &"wakeLock".into()).ok()?;
        found.is_object().then(|| found.unchecked_into())
    }

    /// Asks for the lock. A refusal is not an error worth showing: the card
    /// works without it.
    fn acquire() {
        let Some(api) = api() else { return };
        spawn_local(async move {
            let Ok(lock) = JsFuture::from(api.request("screen")).await else {
                return;
            };
            let lock: Sentinel = lock.unchecked_into();
            if WANTED.get() {
                HELD.set(Some(lock));
            } else {
                // The card closed while the browser was deciding.
                drop(JsFuture::from(lock.release()).await);
            }
        });
    }

    pub fn hold() {
        WANTED.set(true);
        if api().is_none() {
            return;
        }
        if !LISTENING.replace(true) {
            // The browser drops the lock whenever the page is hidden.
            let _ = window_event_listener_untyped("visibilitychange", |_| {
                if WANTED.get()
                    && document().visibility_state() == web_sys::VisibilityState::Visible
                {
                    HELD.take();
                    acquire();
                }
            });
        }
        acquire();
    }

    pub fn release() {
        WANTED.set(false);
        if let Some(lock) = HELD.take() {
            spawn_local(async move {
                drop(JsFuture::from(lock.release()).await);
            });
        }
    }
}
