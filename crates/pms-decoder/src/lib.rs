//! The barcode decoder: rxing behind a Web Worker entry point.
//!
//! Built as an rlib for native benches and as a cdylib for the worker.

use wasm_bindgen::prelude::wasm_bindgen;

/// The decoder's version, so the page can tell which build its worker runs.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_the_crate_version() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
    }
}
