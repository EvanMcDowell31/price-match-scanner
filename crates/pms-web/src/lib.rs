//! The Price Match Scanner app: Leptos with client-side rendering, compiled to
//! wasm.
//!
//! Browser-only code sits behind `cfg(target_arch = "wasm32")`, so the crate
//! also compiles natively and its pure parts run under `cargo test`.
//!
//! The module layout is fixed by the app shell (T30); each module's doc
//! comment names the task that fills it. The shell's shared API:
//! [`route::Route`] (hash routes), [`state::AppState`] (the context every
//! screen reads with [`state::use_app_state`]), and [`ui::ScreenHeading`] and
//! [`ui::LiveRegion`].

pub mod app;
pub mod camera;
pub mod clock;
pub mod error;
pub mod lookup;
pub mod relay_client;
pub mod route;
pub mod screens;
pub mod state;
pub mod store;
pub mod store_picker;
pub mod sw;
pub mod transport;
pub mod ui;
pub mod verdict;

/// Entry point: wasm-bindgen runs it once the module is initialised. It
/// installs the panic hook, creates the app state, registers the service
/// worker and mounts the app.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    use leptos::prelude::*;

    error::install_panic_hook();
    // Signals made outside any owner live as long as the page, as the app does.
    let state = state::AppState::new();
    sw::start(state);
    leptos::mount::mount_to_body(move || view! { <app::App state /> });
}
