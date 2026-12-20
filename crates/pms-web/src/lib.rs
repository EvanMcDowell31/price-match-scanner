//! The Price Match Scanner app: Leptos with client-side rendering, compiled to
//! wasm.
//!
//! Browser-only code sits behind `cfg(target_arch = "wasm32")`, so the crate
//! also compiles natively and its pure parts run under `cargo test`.

use leptos::prelude::*;

/// The app's name, shown as the page's heading.
pub const APP_NAME: &str = "Price Match Scanner";

/// The root component.
#[component]
pub fn App() -> impl IntoView {
    view! { <h1>{APP_NAME}</h1> }
}

/// Entry point: wasm-bindgen runs it once the module is initialised.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}

#[cfg(test)]
mod tests {
    #[test]
    fn app_name() {
        assert_eq!(super::APP_NAME, "Price Match Scanner");
    }
}
